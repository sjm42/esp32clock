// config.rs

use anyhow::Context;
use crc::{CRC_32_ISCSI, Crc};
use esp_idf_svc::nvs;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::*;

/// `Stored` is kept here, but for the CA certificate.
const CONFIG_NAME: &str = "cfg_v3";
/// The CA certificate has a place of its own. Lack of space for it must not put the other settings at risk.
const CA_NAME: &str = "mqtt_ca";
/// Firmware 3.0 and 3.1 stored `OldStored` here. It is read until new settings are saved, and stays for a rollback.
const V2_CONFIG_NAME: &str = "cfg_v2";
/// Firmware 2 stored `OldConfig` alone here, which is treated likewise.
const V1_CONFIG_NAME: &str = "cfg";
const MAX_STORED_BYTES: usize = 1024;
const DEFAULT_API_PORT: u16 = 80;
/// Most of the NVS partition is taken, and has to hold this next to two copies of the settings.
const MAX_MQTT_CA_BYTES: usize = 3072;
const MAX_MQTT_LOGIN_BYTES: usize = 128;
const SECRETS: [&str; 2] = ["wifi_pass", "mqtt_password"];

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
    pub mqtt_username: String,
    pub mqtt_password: String,
    /// Check the broker's certificate, against `mqtt_ca` if there is one and the public CAs otherwise.
    pub mqtt_verify: bool,
    /// In PEM format.
    pub mqtt_ca: String,

    pub lang: MyLang,
    pub tz: String,
    pub lat: f32,
    pub lon: f32,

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

/// The settings up to firmware 3.1. Their order is a storage format, so this must not change.
#[allow(dead_code, reason = "the settings of the DS18B20 sensor are only skipped")]
#[derive(Deserialize)]
struct OldConfig {
    port: u16,
    wifi_ssid: String,
    wifi_pass: String,
    wifi_wpa2ent: bool,
    wifi_username: String,
    v4dhcp: bool,
    v4addr: net::Ipv4Addr,
    v4mask: u8,
    v4gw: net::Ipv4Addr,
    dns1: net::Ipv4Addr,
    dns2: net::Ipv4Addr,
    mqtt_enable: bool,
    mqtt_url: String,
    mqtt_topic: String,
    lang: MyLang,
    tz: String,
    lat: f32,
    lon: f32,
    sensor_enable: bool,
    sensor_topic: String,
    led_intensity_day: u8,
    led_intensity_night: u8,
    display_shutoff_enable: bool,
}

#[derive(Deserialize)]
struct OldStored {
    config: OldConfig,
    admin_token: Option<TokenHash>,
}

impl From<OldStored> for Stored {
    fn from(
        OldStored {
            config: old,
            admin_token,
        }: OldStored,
    ) -> Self {
        let config = MyConfig {
            port: old.port,
            wifi_ssid: old.wifi_ssid,
            wifi_pass: old.wifi_pass,
            wifi_wpa2ent: old.wifi_wpa2ent,
            wifi_username: old.wifi_username,
            v4dhcp: old.v4dhcp,
            v4addr: old.v4addr,
            v4mask: old.v4mask,
            v4gw: old.v4gw,
            dns1: old.dns1,
            dns2: old.dns2,
            mqtt_enable: old.mqtt_enable,
            mqtt_url: old.mqtt_url,
            mqtt_topic: old.mqtt_topic,
            lang: old.lang,
            tz: old.tz,
            lat: old.lat,
            lon: old.lon,
            led_intensity_day: old.led_intensity_day,
            led_intensity_night: old.led_intensity_night,
            display_shutoff_enable: old.display_shutoff_enable,
            ..MyConfig::default()
        };
        Self { config, admin_token }
    }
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
            mqtt_username: String::new(),
            mqtt_password: String::new(),
            mqtt_verify: true,
            mqtt_ca: String::new(),

            lang: MyLang::Eng,
            tz: "Europe/Helsinki".into(),
            lat: 61.5, // Tampere
            lon: 23.8, //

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
        let keep_mqtt_password = changes.contains_key("mqtt_password");
        for (name, value) in changes {
            match settings.get_mut(&name) {
                Some(setting) => *setting = value,
                None => bail!("Unknown setting {name:?}"),
            }
            if let Err(error) = MyConfig::deserialize(&settings) {
                bail!("{name}: {error}");
            }
        }
        let mut config = MyConfig::deserialize(&settings)?;
        if !keep_mqtt_password && broker::host(&config.mqtt_url) != broker::host(&self.mqtt_url) {
            // Never send the password of one broker to another.
            config.mqtt_password.clear();
        }
        config.validated()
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

        self.mqtt_url = self.mqtt_url.trim().to_owned();
        if self.mqtt_enable && broker::tls(&self.mqtt_url).is_none() {
            bail!("The MQTT broker must be like mqtt://broker.example:1883 or mqtts://broker.example:8883");
        }
        if self.mqtt_username.len().max(self.mqtt_password.len()) > MAX_MQTT_LOGIN_BYTES {
            bail!("The MQTT username and password must have at most {MAX_MQTT_LOGIN_BYTES} bytes");
        }
        if self.mqtt_username.contains('\0') || self.mqtt_password.contains('\0') {
            bail!("The MQTT username and password must not have NUL characters");
        }
        self.mqtt_ca = self.mqtt_ca.trim().to_owned();
        if !self.mqtt_ca.is_empty() && !is_certificate(&self.mqtt_ca, MAX_MQTT_CA_BYTES) {
            bail!("The MQTT CA certificate must be in PEM format and have at most {MAX_MQTT_CA_BYTES} characters");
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
        let mut stored: Self = read(nvs, CONFIG_NAME)
            .or_else(|| {
                let old: OldStored = read(nvs, V2_CONFIG_NAME)?;
                info!("Using the settings of firmware 3.1 or older");
                Some(old.into())
            })
            .or_else(|| {
                let config = read(nvs, V1_CONFIG_NAME)?;
                info!("Using the settings of firmware 2");
                let admin_token = None;
                Some(OldStored { config, admin_token }.into())
            })?;
        stored.config.mqtt_ca = read_ca(nvs).unwrap_or_else(|error| {
            error!("Could not read the MQTT CA certificate from nvs: {error:#}");
            String::new()
        });
        Some(stored)
    }

    pub fn to_nvs(&self, nvs: &mut nvs::EspNvs<nvs::NvsDefault>) -> anyhow::Result<()> {
        let mut settings = self.clone();
        let ca = std::mem::take(&mut settings.config.mqtt_ca);
        let crc = Crc::<u32>::new(&CRC_32_ISCSI);
        let data = postcard::to_allocvec_crc32(&settings, crc.digest())?;
        if data.len() > MAX_STORED_BYTES {
            bail!("The settings are too long");
        }
        write_ca(nvs, &ca).context("Could not save the MQTT CA certificate")?;
        nvs.set_blob(CONFIG_NAME, &data)
            .context("Could not save the settings")?;
        info!("Saved {} bytes of settings to nvs.", data.len());
        Ok(())
    }

    /// Restore the defaults, and forget the admin token and everything that older firmware stored.
    pub fn factory_reset(nvs: &mut nvs::EspNvs<nvs::NvsDefault>) -> anyhow::Result<()> {
        Self::default().to_nvs(nvs)?;
        nvs.remove(V2_CONFIG_NAME)?;
        nvs.remove(V1_CONFIG_NAME)?;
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

fn read_ca(nvs: &nvs::EspNvs<nvs::NvsDefault>) -> anyhow::Result<String> {
    let Some(len) = nvs.blob_len(CA_NAME)? else {
        return Ok(String::new());
    };
    let mut buffer = vec![0_u8; len];
    let data = nvs.get_blob(CA_NAME, &mut buffer)?.unwrap_or_default();
    Ok(std::str::from_utf8(data)?.to_owned())
}

fn write_ca(nvs: &mut nvs::EspNvs<nvs::NvsDefault>, ca: &str) -> anyhow::Result<()> {
    if ca.is_empty() {
        nvs.remove(CA_NAME)?;
    } else if !read_ca(nvs).is_ok_and(|saved| saved == ca) && nvs.set_blob(CA_NAME, ca.as_bytes()).is_err() {
        // There may not be space for the old and the new one at once.
        nvs.remove(CA_NAME)?;
        nvs.set_blob(CA_NAME, ca.as_bytes())?;
    }
    Ok(())
}

/// Whether the text looks like one or more certificates in PEM format.
pub(crate) fn is_certificate(pem: &str, max_len: usize) -> bool {
    pem.len() <= max_len
        && pem.starts_with("-----BEGIN CERTIFICATE-----")
        && pem.ends_with("-----END CERTIFICATE-----")
        && !pem.contains('\0')
}

pub fn token_hash(token: &str) -> TokenHash {
    Sha256::digest(token.as_bytes()).into()
}
// EOF
