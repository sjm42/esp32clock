// config.rs

use crc::{CRC_32_ISCSI, Crc};
use esp_idf_svc::nvs;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::*;

/// Firmware 3 stores `Stored` here.
const CONFIG_NAME: &str = "cfg_v2";
/// Firmware 2 stored `MyConfig` alone here. It is read until new settings are saved, and stays for a rollback.
const LEGACY_CONFIG_NAME: &str = "cfg";
const MAX_STORED_BYTES: usize = 1024;
const DEFAULT_API_PORT: u16 = 80;
const SECRETS: [&str; 1] = ["wifi_pass"];

pub type TokenHash = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum MyLang {
    Eng,
    Fin,
}

/// The field order is the storage format. Add new settings to `Stored`, or under a new NVS key.
#[derive(Clone, Serialize, Deserialize)]
pub struct MyConfig {
    pub port: u16,

    pub wifi_ssid: String,
    pub wifi_pass: String,
    pub wifi_wpa2ent: bool,
    pub wifi_username: String,

    pub v4dhcp: bool,
    pub v4addr: net::Ipv4Addr,
    pub v4mask: u8,
    pub v4gw: net::Ipv4Addr,
    pub dns1: net::Ipv4Addr,
    pub dns2: net::Ipv4Addr,

    pub mqtt_enable: bool,
    pub mqtt_url: String,
    pub mqtt_topic: String,

    pub lang: MyLang,
    pub tz: String,
    pub lat: f32,
    pub lon: f32,

    pub sensor_enable: bool,
    pub sensor_topic: String,

    pub led_intensity_day: u8,
    pub led_intensity_night: u8,
    pub display_shutoff_enable: bool,
}

/// Everything that is saved to NVS.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Stored {
    pub config: MyConfig,
    /// SHA-256 of the admin token.
    pub admin_token: Option<TokenHash>,
}

impl Default for MyConfig {
    fn default() -> Self {
        Self {
            port: option_env!("API_PORT")
                .unwrap_or("-")
                .parse()
                .unwrap_or(DEFAULT_API_PORT),

            wifi_ssid: option_env!("WIFI_SSID").unwrap_or("internet").into(),
            wifi_pass: option_env!("WIFI_PASS").unwrap_or("").into(),
            wifi_wpa2ent: false,
            wifi_username: String::new(),

            v4dhcp: true,
            v4addr: net::Ipv4Addr::UNSPECIFIED,
            v4mask: 0,
            v4gw: net::Ipv4Addr::UNSPECIFIED,
            dns1: net::Ipv4Addr::UNSPECIFIED,
            dns2: net::Ipv4Addr::UNSPECIFIED,

            mqtt_enable: false,
            mqtt_url: "mqtt://127.0.0.1:1883".into(),
            mqtt_topic: "out_temperature".into(),

            lang: MyLang::Eng,
            tz: "Europe/Helsinki".into(),
            lat: 61.5, // Tampere
            lon: 23.8, //

            sensor_enable: false,
            sensor_topic: String::new(),

            led_intensity_day: 4,
            led_intensity_night: 0,
            display_shutoff_enable: false,
        }
    }
}

impl MyConfig {
    /// By way of text, since a direct conversion turns an f32 of 23.8 into 23.799999237060547.
    fn json(&self) -> anyhow::Result<Value> {
        Ok(serde_json::from_str(&serde_json::to_string(self)?)?)
    }

    /// The settings as the API shows them. Secrets are left out, and `<name>_set` tells whether there is one.
    pub fn public(&self) -> anyhow::Result<Value> {
        let mut settings = self.json()?;
        if let Some(settings) = settings.as_object_mut() {
            for name in SECRETS {
                let is_set = settings
                    .remove(name)
                    .is_some_and(|secret| secret.as_str().is_some_and(|secret| !secret.is_empty()));
                settings.insert(format!("{name}_set"), is_set.into());
            }
        }
        Ok(settings)
    }

    /// Only the secrets, which `public()` leaves out.
    pub fn secrets(&self) -> anyhow::Result<Value> {
        let mut settings = self.json()?;
        if let Some(settings) = settings.as_object_mut() {
            settings.retain(|name, _| SECRETS.contains(&name.as_str()));
        }
        Ok(settings)
    }

    /// These settings with the named ones changed, if the result is valid.
    pub fn changed(&self, changes: Map<String, Value>) -> anyhow::Result<Self> {
        let mut settings = self.json()?;
        for (name, value) in changes {
            match settings.get_mut(&name) {
                Some(setting) => *setting = value,
                None => bail!("Unknown setting {name:?}"),
            }
            if let Err(error) = MyConfig::deserialize(&settings) {
                bail!("{name}: {error}");
            }
        }
        MyConfig::deserialize(&settings)?.validated()
    }

    fn validated(mut self) -> anyhow::Result<Self> {
        if self.port == 0 {
            bail!("The port must be 1 to 65535");
        }
        if !(1..=32).contains(&self.wifi_ssid.len()) {
            bail!("The WiFi SSID must have 1 to 32 bytes");
        }
        if self.wifi_wpa2ent {
            if self.wifi_username.is_empty() || self.wifi_username.len() > 127 {
                bail!("WPA2 Enterprise needs a username of at most 127 bytes");
            }
            if self.wifi_pass.len() > 127 {
                bail!("The WiFi password must have at most 127 bytes");
            }
        } else {
            self.wifi_username.clear();
            if !self.wifi_pass.is_empty() && !(8..=64).contains(&self.wifi_pass.len()) {
                bail!("The WiFi password must have 8 to 64 bytes, or none for an open network");
            }
        }

        if self.v4dhcp {
            let unset = net::Ipv4Addr::UNSPECIFIED;
            (self.v4addr, self.v4mask, self.v4gw, self.dns1, self.dns2) = (unset, 0, unset, unset, unset);
        } else if self.v4mask > 30 {
            bail!("The IPv4 mask length must be 0 to 30");
        }

        self.tz = match timezone::canonical(&self.tz) {
            Some(tz) => tz.to_owned(),
            None => bail!("Unknown time zone {:?}", self.tz),
        };
        if !(-90.0..=90.0).contains(&self.lat) {
            bail!("The latitude must be -90 to 90");
        }
        if !(-180.0..=180.0).contains(&self.lon) {
            bail!("The longitude must be -180 to 180");
        }

        // MAX7219 has 4 bits for intensity, i.e. values 0-15
        self.led_intensity_night = self.led_intensity_night.min(15);
        self.led_intensity_day = self.led_intensity_day.min(15);
        Ok(self)
    }
}

impl Stored {
    pub fn from_nvs(nvs: &nvs::EspNvs<nvs::NvsDefault>) -> Option<Self> {
        read(nvs, CONFIG_NAME).or_else(|| {
            let config = read(nvs, LEGACY_CONFIG_NAME)?;
            info!("Using the settings of firmware 2");
            Some(Self {
                config,
                admin_token: None,
            })
        })
    }

    pub fn to_nvs(&self, nvs: &mut nvs::EspNvs<nvs::NvsDefault>) -> anyhow::Result<()> {
        let crc = Crc::<u32>::new(&CRC_32_ISCSI);
        let data = postcard::to_allocvec_crc32(self, crc.digest())?;
        if data.len() > MAX_STORED_BYTES {
            bail!("The settings are too long");
        }
        nvs.set_blob(CONFIG_NAME, &data)?;
        info!("Saved {} bytes of settings to nvs.", data.len());
        Ok(())
    }

    /// Restore the defaults, and forget the admin token and everything that firmware 2 stored.
    pub fn factory_reset(nvs: &mut nvs::EspNvs<nvs::NvsDefault>) -> anyhow::Result<()> {
        Self::default().to_nvs(nvs)?;
        nvs.remove(LEGACY_CONFIG_NAME)?;
        nvs.remove(AP_MODE_NVS_KEY)?;
        Ok(())
    }
}

fn read<T: DeserializeOwned>(nvs: &nvs::EspNvs<nvs::NvsDefault>, name: &str) -> Option<T> {
    let mut buffer = vec![0_u8; MAX_STORED_BYTES];
    let data = match nvs.get_blob(name, &mut buffer) {
        Ok(Some(data)) => data,
        Ok(None) => return None,
        Err(error) => {
            error!("Could not read {name} from nvs: {error}");
            return None;
        }
    };
    let crc = Crc::<u32>::new(&CRC_32_ISCSI);
    postcard::from_bytes_crc32(data, crc.digest())
        .inspect_err(|error| error!("Could not decode {name} from nvs: {error}"))
        .ok()
}

pub fn token_hash(token: &str) -> TokenHash {
    Sha256::digest(token.as_bytes()).into()
}
// EOF
