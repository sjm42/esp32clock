// bin/esp32clock.rs

#![warn(clippy::large_futures)]

use anyhow::Context;
use esp_idf_hal::{
    delay::FreeRtos,
    gpio::{Input, PinDriver, Pull},
};
use esp_idf_svc::{eventloop::EspSystemEventLoop, nvs, ping, timer::EspTaskTimerService, wifi::WifiDriver};
use esp_idf_sys::esp;
use esp32clock::*;
use one_wire_bus::OneWire;

/// The descriptor of `esp_idf_sys::esp_app_desc!`, with the display backend in the project name.
#[unsafe(no_mangle)]
#[used]
#[unsafe(link_section = ".rodata_desc")]
#[allow(non_upper_case_globals)]
pub static esp_app_desc: esp_idf_sys::esp_app_desc_t = esp_idf_sys::esp_app_desc_t {
    magic_word: esp_idf_sys::ESP_APP_DESC_MAGIC_WORD,
    secure_version: 0,
    reserv1: [0; 2],
    version: c_text(FW_VERSION),
    project_name: c_text(FW_PROJECT),
    time: c_text(esp_idf_sys::build_time::build_time_utc!("%H:%M:%S")),
    date: c_text(esp_idf_sys::build_time::build_time_utc!("%Y-%m-%d")),
    idf_ver: c_text(esp_idf_sys::const_format::formatcp!(
        "{}.{}.{}",
        esp_idf_sys::ESP_IDF_VERSION_MAJOR,
        esp_idf_sys::ESP_IDF_VERSION_MINOR,
        esp_idf_sys::ESP_IDF_VERSION_PATCH
    )),
    app_elf_sha256: [0; 32],
    min_efuse_blk_rev_full: esp_idf_sys::CONFIG_ESP_EFUSE_BLOCK_REV_MIN_FULL as _,
    max_efuse_blk_rev_full: esp_idf_sys::CONFIG_ESP_EFUSE_BLOCK_REV_MAX_FULL as _,
    mmu_page_size: 0,
    spi_flash_mode: esp_idf_sys::CONFIG_ESPTOOLPY_FLASHMODE_VAL as _,
    reserv3: [0; 2],
    reserv2: [0; 18],
};

const fn c_text<const N: usize>(text: &str) -> [libc::c_char; N] {
    let bytes = text.as_bytes();
    assert!(bytes.len() < N);
    let mut field = [0; N];
    let mut index = 0;
    while index < bytes.len() {
        field[index] = bytes[index] as libc::c_char;
        index += 1;
    }
    field
}

const CONFIG_RESET_COUNT: i32 = 9;
const BUTTON_POLL_MS: u64 = 500;
const BUTTON_BLINK_MS: u64 = 500;
const BUTTON_COUNTDOWN_STEP_MS: u64 = 500;

fn main() {
    esp_idf_sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();

    if let Err(error) = run() {
        error!("Fatal application error: {error:#}");
    }
    info!("Application stopped, rebooting...");
    FreeRtos::delay_ms(3000);
    esp_idf_hal::reset::restart();
}

fn run() -> anyhow::Result<()> {
    // eventfd is needed by our mio poll implementation.  Note you should set max_fds
    // higher if you have other code that may need eventfd.

    #[allow(clippy::needless_update)]
    let config = esp_idf_sys::esp_vfs_eventfd_config_t {
        max_fds: 1,
        ..Default::default()
    };
    esp! { unsafe { esp_idf_sys::esp_vfs_eventfd_register(&config) } }?;

    // comment or uncomment these, if you encounter this boot error:
    // E (439) esp_image: invalid segment length 0xXXXX
    // this means that the code size is not 32bit aligned
    // and any small change to the code will likely fix it.
    info!("Hello.");
    info!("Starting up, firmware version {}", FW_VERSION);
    let slot = ota::running_slot()?;
    info!("OTA slot: {}{}", slot.0, if slot.1 { " (new firmware)" } else { "" });

    let sysloop = EspSystemEventLoop::take()?;
    let timer = EspTaskTimerService::new()?;
    let nvs_default_partition = nvs::EspDefaultNvsPartition::take()?;

    let ns = env!("CARGO_BIN_NAME");
    #[cfg_attr(not(feature = "reset_settings"), allow(unused_mut))]
    let mut nvs = nvs::EspNvs::new(nvs_default_partition.clone(), ns, true)
        .with_context(|| format!("Could not get NVS namespace {ns}"))?;
    info!("Got namespace {ns:?} from default partition");

    #[cfg(feature = "reset_settings")]
    let stored = {
        Stored::factory_reset(&mut nvs)?;
        Stored::default()
    };

    #[cfg(not(feature = "reset_settings"))]
    // Defaults are not saved, so that settings this firmware cannot read stay for one that can.
    let stored = Stored::from_nvs(&nvs).unwrap_or_else(|| {
        error!("No usable settings in nvs, using defaults");
        Stored::default()
    });
    let config = &stored.config;
    info!("My config: {}", config.public()?);

    let ap_mode = matches!(nvs.get_u8(AP_MODE_NVS_KEY)?, Some(1));
    if ap_mode {
        info!("One-shot AP mode requested for this boot.");
        let _ = nvs.remove(AP_MODE_NVS_KEY)?;
    }

    info!("Setting timezone...");
    let tz_s = &config.tz;
    let tz = Zone::from_setting(tz_s).unwrap_or_else(|| {
        error!("Unknown timezone {tz_s:?}, defaulting to UTC.");
        Zone::UTC
    });

    let peripherals = Peripherals::take()?;
    let pins = peripherals.pins;

    let spi = peripherals.spi2;
    let sclk = pins.gpio0.degrade_output();
    let cs = pins.gpio1.degrade_output();
    #[cfg(feature = "max7219")]
    let sdo = pins.gpio2.degrade_output();
    #[cfg(feature = "ws2812")]
    let sdo = pins.gpio7.degrade_output();
    let button = PinDriver::input(pins.gpio9.degrade_input(), Pull::Up)?;
    let mypins = MyPins { spi, sclk, sdo, cs };

    let activity_led = gpio::PinDriver::output(pins.gpio8.degrade_output())?;
    let onewire_pin = gpio::PinDriver::input_output_od(pins.gpio10.degrade_input_output(), Pull::Up)?;
    let mut one_wire_bus =
        OneWire::new(onewire_pin).map_err(|error| anyhow::anyhow!("Could not initialize OneWire: {error:?}"))?;
    let onewire_addr = if ap_mode {
        info!("Sensor is disabled in AP mode.");
        one_wire_bus::Address(0)
    } else if config.sensor_enable {
        info!("Sensor: scanning 1-wire devices...");

        if let Ok(a) = scan_1wire(&mut one_wire_bus) {
            info!("Onewire response: {a:#?}");
            a
        } else {
            one_wire_bus::Address(0)
        }
    } else {
        info!("Sensor is disabled.");
        one_wire_bus::Address(0)
    };

    let state = Box::pin(MyState::new(ap_mode, stored, nvs, onewire_addr, tz, slot, activity_led));
    let shared_state = Arc::new(state);

    let wifidriver = WifiDriver::new(peripherals.modem, sysloop.clone(), Some(nvs_default_partition))?;

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(Box::pin(async move {
            shared_state.led_off().await.ok();
            let wifi_loop = WifiLoop {
                state: shared_state.clone(),
            };

            info!("Entering main loop...");
            tokio::select! {
                result = Box::pin(poll_reset(shared_state.clone(), button)) => { error!("poll_reset() ended: {result:?}"); }
                result = Box::pin(run_clock(shared_state.clone(), mypins)) => { error!("run_clock() ended: {result:?}"); }
                result = Box::pin(poll_sensor(shared_state.clone(), one_wire_bus)) => { error!("poll_sensor() ended: {result:?}"); }
                result = Box::pin(run_mqtt(shared_state.clone())) => { error!("run_mqtt() ended: {result:?}"); }
                result = Box::pin(run_api_server(shared_state.clone())) => { error!("run_api_server() ended: {result:?}"); }
                result = Box::pin(wifi_loop.run(wifidriver, sysloop, timer)) => { error!("wifi_loop.run() ended: {result:?}"); }
                result = Box::pin(pinger(shared_state.clone())) => { error!("pinger() ended: {result:?}"); }
            };
        }));

    Ok(())
}

async fn pinger(state: Arc<std::pin::Pin<Box<MyState>>>) -> anyhow::Result<()> {
    if state.ap_mode {
        info!("Ping watchdog is disabled in AP mode.");
        loop {
            sleep(Duration::from_secs(3600)).await;
        }
    }

    loop {
        sleep(Duration::from_secs(300)).await;

        if !*state.wifi_up.read().await || state.updating.load(Ordering::Relaxed) {
            continue;
        }
        let generation = state.wifi_generation.load(Ordering::Relaxed);
        // Copy out the target so no network-state lock is held during ping or sleep.
        let ping_ip = *state.ping_ip.read().await;
        if let Some(ping_ip) = ping_ip {
            let if_idx = *state.if_index.read().await;
            if if_idx > 0 {
                tracing::log::debug!("Starting ping {ping_ip} (if_idx {if_idx})");
                let conf = ping::Configuration {
                    count: 2,
                    interval: Duration::from_millis(500),
                    timeout: Duration::from_millis(200),
                    data_size: 64,
                    tos: 0,
                };
                let mut ping = ping::EspPing::new(if_idx);
                state.led_on().await.ok();
                let res = ping.ping(ping_ip, &conf);
                state.led_off().await.ok();
                tracing::log::info!("Pinger result: {res:?}");
                if !matches!(res, Ok(ref summary) if summary.received > 0) {
                    sleep(Duration::from_millis(2000)).await;
                    if state.updating.load(Ordering::Relaxed)
                        || !*state.wifi_up.read().await
                        || state.wifi_generation.load(Ordering::Relaxed) != generation
                        || *state.ping_ip.read().await != Some(ping_ip)
                        || *state.if_index.read().await != if_idx
                    {
                        info!("Network changed or an update began during ping; not rebooting.");
                        continue;
                    }
                    tracing::log::error!("Ping failed on unchanged connection, rebooting.");
                    esp_idf_hal::reset::restart();
                }
            } else {
                tracing::log::error!("No if_index. wat?");
            }
        }
    }
}

async fn poll_reset(mut state: Arc<std::pin::Pin<Box<MyState>>>, button: PinDriver<'_, Input>) -> anyhow::Result<()> {
    loop {
        sleep(Duration::from_millis(BUTTON_POLL_MS)).await;

        if *state.reset.read().await && !state.updating.load(Ordering::Relaxed) {
            esp_idf_hal::reset::restart();
        }

        if button.is_low() {
            Box::pin(reset_button(&mut state, &button)).await?;
        }
    }
}

async fn reset_button<'a>(
    state: &mut Arc<std::pin::Pin<Box<MyState>>>,
    button: &PinDriver<'a, Input>,
) -> anyhow::Result<()> {
    let mut reset_cnt = CONFIG_RESET_COUNT;
    let mut blink_on = true;
    let mut blink_elapsed_ms = 0;
    let mut countdown_elapsed_ms = 0;

    while button.is_low() {
        if countdown_elapsed_ms == 0 {
            error!("Reset? {reset_cnt}");
            *state.reset_display.write().await = ResetDisplayState::Countdown(reset_cnt);

            if reset_cnt == 0 {
                error!("Factory resetting...");
                *state.reset_display.write().await = ResetDisplayState::FactoryResetting;
                state.led_on().await?;

                {
                    let mut nvs = state.nvs.write().await;
                    Stored::factory_reset(&mut nvs)?;
                }
                sleep(Duration::from_secs(5)).await;
                esp_idf_hal::reset::restart();
            }

            reset_cnt -= 1;
        }

        if blink_elapsed_ms == 0 {
            state.set_led(blink_on).await?;
            blink_on = !blink_on;
        }

        sleep(Duration::from_millis(BUTTON_POLL_MS)).await;
        blink_elapsed_ms = (blink_elapsed_ms + BUTTON_POLL_MS) % BUTTON_BLINK_MS;
        countdown_elapsed_ms = (countdown_elapsed_ms + BUTTON_POLL_MS) % BUTTON_COUNTDOWN_STEP_MS;
    }

    *state.reset_display.write().await = ResetDisplayState::None;
    state.led_off().await?;

    if !state.ap_mode {
        info!("Short button press, rebooting into AP mode for manual configuration.");
        state.request_ap_mode_on_next_boot().await?;
        sleep(Duration::from_millis(250)).await;
        esp_idf_hal::reset::restart();
    }

    Ok(())
}
// EOF
