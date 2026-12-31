// state.rs

use std::sync::atomic::AtomicBool;

use esp_idf_hal::{gpio::AnyOutputPin, spi::SPI2};
use esp_idf_svc::nvs;
use one_wire_bus::Address;

use crate::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResetDisplayState {
    None,
    Countdown(i32),
    FactoryResetting,
}

pub struct MyPins {
    pub spi: SPI2<'static>,
    pub sclk: AnyOutputPin<'static>,
    pub sdo: AnyOutputPin<'static>,
    pub cs: AnyOutputPin<'static>,
}

pub struct MyState {
    pub ap_mode: bool,
    pub config: MyConfig,
    pub admin_token: Option<TokenHash>,
    pub onewire_addr: Address,
    pub tz: Zone,
    pub ota_slot: String,
    /// The bootloader returns to the previous firmware if a new one does not work.
    pub rollback: bool,
    pub boot_instant: std::time::Instant,

    pub api_cnt: AtomicU32,
    pub nvs: RwLock<nvs::EspNvs<nvs::NvsDefault>>,
    pub activity_led: Mutex<gpio::PinDriver<'static, gpio::Output>>,
    pub wifi_up: RwLock<bool>,
    // Updated by the ESP event task even while a blocking ping occupies the Rust executor.
    pub wifi_generation: AtomicU32,
    pub if_index: RwLock<u32>,
    pub ip_addr: RwLock<Ipv4Addr>,
    pub ping_ip: RwLock<Option<Ipv4Addr>>,
    pub myid: RwLock<String>,
    pub display_enabled: RwLock<bool>,
    pub temp: RwLock<f32>,
    pub temp_t: RwLock<i64>,
    pub meas: RwLock<f32>,
    pub meas_updated: RwLock<bool>,
    pub msg: RwLock<Option<String>>,
    pub reset_display: RwLock<ResetDisplayState>,

    pub reset: RwLock<bool>,

    /// The running firmware is new, and is confirmed once it serves the API.
    pub unconfirmed: AtomicBool,
    /// While set, nothing but the update and the button restarts the device.
    pub updating: AtomicBool,
    pub ota_written: AtomicU32,
    /// Zero if the size of the image is not known.
    pub ota_total: AtomicU32,
}

impl MyState {
    pub fn new(
        ap_mode: bool,
        stored: Stored,
        nvs: nvs::EspNvs<nvs::NvsDefault>,
        onewire_addr: Address,
        tz: Zone,
        (ota_slot, unconfirmed): (String, bool),
        activity_led: gpio::PinDriver<'static, gpio::Output>,
    ) -> Self {
        MyState {
            ap_mode,
            config: stored.config,
            admin_token: stored.admin_token,
            onewire_addr,
            tz,
            ota_slot,
            rollback: ota::bootloader_has_rollback(),
            boot_instant: std::time::Instant::now(),

            api_cnt: 0.into(),
            nvs: RwLock::new(nvs),
            activity_led: Mutex::new(activity_led),
            wifi_up: RwLock::new(false),
            wifi_generation: AtomicU32::new(0),
            if_index: RwLock::new(0),
            ip_addr: RwLock::new(net::Ipv4Addr::new(0, 0, 0, 0)),
            ping_ip: RwLock::new(None),
            myid: RwLock::new("esp32clock".into()),
            display_enabled: RwLock::new(true),
            temp: RwLock::new(NO_TEMP),
            temp_t: RwLock::new(0),
            meas: RwLock::new(NO_TEMP),
            meas_updated: RwLock::new(false),
            msg: RwLock::new(None),
            reset_display: RwLock::new(ResetDisplayState::None),
            reset: RwLock::new(false),

            unconfirmed: unconfirmed.into(),
            updating: false.into(),
            ota_written: 0.into(),
            ota_total: 0.into(),
        }
    }

    pub async fn set_led(&self, enabled: bool) -> anyhow::Result<()> {
        let mut led = self.activity_led.lock().await;
        if enabled {
            led.set_low()?;
        } else {
            led.set_high()?;
        }
        Ok(())
    }

    pub async fn led_on(&self) -> anyhow::Result<()> {
        self.set_led(true).await
    }

    pub async fn led_off(&self) -> anyhow::Result<()> {
        self.set_led(false).await
    }

    pub async fn pulse_led(&self, duration: Duration) -> anyhow::Result<()> {
        self.led_on().await?;
        sleep(duration).await;
        self.led_off().await
    }

    /// Fits the eight characters of the display.
    pub fn update_progress(&self) -> String {
        let (written, total) = (
            self.ota_written.load(Ordering::Relaxed),
            self.ota_total.load(Ordering::Relaxed),
        );
        match (u64::from(written) * 100).checked_div(u64::from(total)) {
            Some(percent) => format!("OTA {:3}%", percent.min(100)),
            None => format!("OTA{:4}K", written / 1024),
        }
    }

    pub async fn request_ap_mode_on_next_boot(&self) -> anyhow::Result<()> {
        self.nvs.write().await.set_u8(AP_MODE_NVS_KEY, 1)?;
        Ok(())
    }
}
// EOF
