// ota.rs

//! Writes a firmware image, uploaded or from a URL, to the inactive OTA slot on a thread of its own.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    sync::atomic::Ordering::Relaxed,
    time::Instant,
};

use anyhow::{Context, ensure};
use axum::body::Bytes;
use esp_idf_svc::{
    http::{
        Method,
        client::{Configuration, EspHttpConnection, FollowRedirectsPolicy},
    },
    ota::{EspFirmwareInfoLoad, EspOta, SlotState},
};
use esp_idf_sys as sys;
use tokio::sync::{mpsc, oneshot};

use crate::{version::update_allowed, *};

/// `Some` carries a piece of the image and `None` marks its end. Without the end mark, the upload was interrupted.
pub(crate) type Upload = mpsc::Sender<Option<Bytes>>;
/// The new version, or why the update failed.
pub(crate) type Outcome = oneshot::Receiver<anyhow::Result<String>>;

const IMAGE_HEADER_LEN: usize = size_of::<sys::esp_image_header_t>()
    + size_of::<sys::esp_image_segment_header_t>()
    + size_of::<sys::esp_app_desc_t>();
const IMAGE_MAGIC: u8 = 0xE9;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(200);
const DOWNLOAD_BUFFER: usize = 4096;
const WORKER_STACK_BYTES: usize = 8 * 1024;
const RESTART_DELAY: Duration = Duration::from_secs(2);
/// Erasing and writing flash keeps the only core busy. A pause after each flash sector lets the lower-priority main
/// task run the display and the web server, and the idle task feed the task watchdog.
const PAUSE_EVERY: usize = 4096;
const PAUSE: Duration = Duration::from_millis(10);
/// `CONFIG_BOOTLOADER_PROJECT_VER` of the first bootloader from this project, which is also the first with rollback.
const ROLLBACK_BOOTLOADER: u32 = 2;

pub(crate) fn upload(
    state: Arc<Pin<Box<MyState>>>,
    size: Option<u32>,
    force: bool,
) -> anyhow::Result<(Upload, Outcome)> {
    let (writer, mut reader) = mpsc::channel(1);
    let outcome = start(state, move |state| {
        state.ota_total.store(size.unwrap_or(0), Relaxed);
        write(state, force, || reader.blocking_recv().context("Upload interrupted"))
    })?;
    Ok((writer, outcome))
}

pub(crate) fn download(state: Arc<Pin<Box<MyState>>>, source: UpdateFirmware) -> anyhow::Result<Outcome> {
    start(state, move |state| {
        let UpdateFirmware {
            url,
            ca_pem,
            insecure,
            force,
        } = source;
        let started = Instant::now();
        // Declared first, so that it outlives the connection.
        let ca = CaStore::load(ca_pem)?;
        let mut connection = open(url, ca.is_some(), insecure)?;
        let size = connection.header("Content-Length").and_then(|size| size.parse().ok());
        state.ota_total.store(size.unwrap_or(0), Relaxed);
        let mut buffer = vec![0_u8; DOWNLOAD_BUFFER];
        write(state, force, || {
            ensure!(started.elapsed() < DOWNLOAD_TIMEOUT, "Firmware download timed out");
            let len = connection.read(&mut buffer).context("Firmware download failed")?;
            Ok((len > 0).then(|| Bytes::copy_from_slice(&buffer[..len])))
        })
    })
}

/// The global CA store of ESP-TLS, which only one firmware download at a time uses.
struct CaStore;

impl CaStore {
    fn load(pem: String) -> anyhow::Result<Option<Self>> {
        if pem.is_empty() {
            return Ok(None);
        }
        let pem = CString::new(pem).context("The CA certificate contains a NUL byte")?;
        let bytes = pem.as_bytes_with_nul();
        // Freed even if loading fails.
        let store = Self;
        // SAFETY: ESP-TLS parses the certificates into memory of its own before it returns.
        sys::esp!(unsafe { sys::esp_tls_set_global_ca_store(bytes.as_ptr(), bytes.len() as u32) })
            .context("Could not read the CA certificate")?;
        Ok(Some(store))
    }
}

impl Drop for CaStore {
    fn drop(&mut self) {
        unsafe { sys::esp_tls_free_global_ca_store() };
    }
}

/// Accepts any server certificate on one connection.
///
/// ESP-TLS requires verification right before it calls the `crt_bundle_attach` hook, so the hook can relax it.
/// Firmware downloads and MQTT choose this separately, while `CONFIG_ESP_TLS_SKIP_SERVER_CERT_VERIFY` would change the
/// default for both.
pub(crate) unsafe extern "C" fn skip_verification(conf: *mut c_void) -> sys::esp_err_t {
    unsafe { sys::mbedtls_ssl_conf_authmode(conf.cast(), sys::MBEDTLS_SSL_VERIFY_NONE as c_int) };
    sys::ESP_OK
}

/// Follows redirects with a new connection each time. ESP-IDF's client crashes if one is reused after a reply with a body.
fn open(mut url: String, custom_ca: bool, insecure: bool) -> anyhow::Result<EspHttpConnection> {
    for _ in 0..5 {
        let https = url.starts_with("https://");
        if https && insecure {
            warn!("Downloading firmware without checking the server's certificate");
        }
        ensure!(
            !https || insecure || clock_is_set(),
            "The time is not set yet, and checking a certificate needs it. Try again later or upload the file"
        );
        let mut connection = EspHttpConnection::new(&Configuration {
            timeout: Some(Duration::from_secs(20)),
            follow_redirects_policy: FollowRedirectsPolicy::FollowNone,
            use_global_ca_store: custom_ca,
            crt_bundle_attach: if insecure {
                Some(skip_verification)
            } else if custom_ca {
                None
            } else {
                Some(sys::esp_crt_bundle_attach)
            },
            buffer_size: Some(2048),
            buffer_size_tx: Some(2048),
            ..Default::default()
        })?;
        connection
            .initiate_request(Method::Get, &url, &[])
            .context(if https && !insecure {
                "Could not connect to the firmware server. Check its address and certificate"
            } else {
                "Could not connect to the firmware server"
            })?;
        connection
            .initiate_response()
            .context("The firmware server did not respond")?;
        match connection.status() {
            200 => return Ok(connection),
            301 | 302 | 303 | 307 | 308 => {
                let next = connection.header("Location").unwrap_or_default();
                // Never from https:// to http://.
                ensure!(
                    next.starts_with("https://") || !https && next.starts_with("http://"),
                    "The firmware server redirects to an address that is not accepted: {next:?}"
                );
                url = next.to_owned();
            }
            status => bail!("The firmware server returned HTTP {status}"),
        }
    }
    bail!("Too many firmware redirects")
}

fn start(
    state: Arc<Pin<Box<MyState>>>,
    work: impl FnOnce(&MyState) -> anyhow::Result<String> + Send + 'static,
) -> anyhow::Result<Outcome> {
    ensure!(
        !state.updating.swap(true, Relaxed),
        "A firmware update is already running"
    );
    state.ota_written.store(0, Relaxed);
    state.ota_total.store(0, Relaxed);
    let (done, outcome) = oneshot::channel();
    let worker_state = state.clone();
    let worker = std::thread::Builder::new()
        .name("ota".into())
        .stack_size(WORKER_STACK_BYTES)
        .spawn(move || {
            info!("Firmware update started");
            let result = work(&worker_state);
            let unused_stack = unsafe { sys::uxTaskGetStackHighWaterMark(std::ptr::null_mut()) };
            let lowest_heap = unsafe { sys::esp_get_minimum_free_heap_size() };
            info!("OTA: {unused_stack} of {WORKER_STACK_BYTES} stack bytes unused, lowest free heap {lowest_heap}");
            let updated = result.is_ok();
            match &result {
                Ok(version) => info!("Firmware {version} written, restarting soon"),
                Err(error) => error!("Firmware update failed: {error:#}"),
            }
            let _ = done.send(result);
            if updated {
                // `updating` stays set, so nothing else happens before the restart.
                std::thread::sleep(RESTART_DELAY);
                esp_idf_hal::reset::restart();
            }
            worker_state.updating.store(false, Relaxed);
        });
    if let Err(error) = worker {
        state.updating.store(false, Relaxed);
        return Err(error).context("Could not start the firmware update");
    }
    Ok(outcome)
}

fn write(
    state: &MyState,
    force: bool,
    mut next: impl FnMut() -> anyhow::Result<Option<Bytes>>,
) -> anyhow::Result<String> {
    // The loader borrows the native C structures from these bytes.
    #[repr(align(16))]
    struct Header([u8; IMAGE_HEADER_LEN]);
    let mut header = Header([0; IMAGE_HEADER_LEN]);
    let mut used = 0;
    let rest = loop {
        let mut bytes = next()?.context("The file is not a firmware image")?;
        let count = bytes.len().min(IMAGE_HEADER_LEN - used);
        header.0[used..used + count].copy_from_slice(&bytes.split_to(count));
        used += count;
        if used == IMAGE_HEADER_LEN {
            break bytes;
        }
    };
    // Nothing is written to flash before the image has been recognized.
    let version = check_header(&header.0, force)?;
    info!("Receiving firmware {version}");

    let mut ota = EspOta::new()?;
    // Erases as the image arrives.
    let mut update = ota.initiate_update_with_known_size(sys::OTA_WITH_SEQUENTIAL_WRITES as usize)?;
    let mut since_pause = 0;
    let mut store = |bytes: &[u8]| -> anyhow::Result<()> {
        update.write(bytes).context("Could not write the firmware to flash")?;
        state.ota_written.fetch_add(bytes.len() as u32, Relaxed);
        since_pause += bytes.len();
        if since_pause >= PAUSE_EVERY {
            since_pause = 0;
            std::thread::sleep(PAUSE);
        }
        Ok(())
    };
    store(&header.0)?;
    if !rest.is_empty() {
        store(&rest)?;
    }
    drop(rest);
    while let Some(bytes) = next()? {
        store(&bytes)?;
    }
    // Verifies the checksum, so an incomplete image is refused here.
    update
        .finish()
        .context("The firmware image is incomplete or damaged")?
        .activate()?;
    Ok(version)
}

fn check_header(header: &[u8; IMAGE_HEADER_LEN], force: bool) -> anyhow::Result<String> {
    let info = EspFirmwareInfoLoad
        .fetch_native(header)
        .context("The file is not a firmware image")?;
    ensure!(
        info.image_header.magic == IMAGE_MAGIC && info.app_desc.magic_word == sys::ESP_APP_DESC_MAGIC_WORD,
        "The file is not a firmware image"
    );
    ensure!(
        u32::from(info.image_header.chip_id) == sys::CONFIG_IDF_FIRMWARE_CHIP_ID,
        "This firmware is for another chip"
    );
    let project = text(&info.app_desc.project_name)?;
    ensure!(
        project == FW_PROJECT,
        "This firmware is for {project:?}, and this device needs {FW_PROJECT:?}"
    );
    let version = text(&info.app_desc.version)?;
    ensure!(
        force || update_allowed(FW_VERSION, &version),
        "Firmware {version} is older than {FW_VERSION}"
    );
    Ok(version)
}

fn text(field: &[c_char]) -> anyhow::Result<String> {
    // SAFETY: `c_char` and `u8` have the same layout.
    let bytes = unsafe { std::slice::from_raw_parts(field.as_ptr().cast::<u8>(), field.len()) };
    Ok(CStr::from_bytes_until_nul(bytes)?.to_string_lossy().into_owned())
}

/// The running slot's name, and whether its image still has to be confirmed.
pub fn running_slot() -> anyhow::Result<(String, bool)> {
    let slot = EspOta::new()?.get_running_slot()?;
    Ok((slot.label.to_string(), slot.state == SlotState::Unverified))
}

/// Keep the running image. A bootloader with rollback returns to the previous one at a restart before this.
pub(crate) fn confirm_running(state: &MyState) {
    match EspOta::new().and_then(|mut ota| ota.mark_running_slot_valid()) {
        Ok(()) if state.unconfirmed.swap(false, Relaxed) => info!("Confirmed the new firmware"),
        Ok(()) => {}
        Err(error) => warn!("Could not confirm the running firmware: {error}"),
    }
}

/// Whether the bootloader on this device returns to the previous image if a new one does not work. OTA updates do not
/// replace the bootloader, so a device needs one USB flash with `./flash` to get it.
pub fn bootloader_has_rollback() -> bool {
    let mut description = sys::esp_bootloader_desc_t::default();
    let found = unsafe { sys::esp_ota_get_bootloader_description(std::ptr::null(), &mut description) };
    found == sys::ESP_OK && description.version >= ROLLBACK_BOOTLOADER
}
// EOF
