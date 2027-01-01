// mqtt.rs

use std::{
    ffi::{CString, c_void},
    sync::atomic::Ordering::Relaxed,
};

use esp_idf_svc::{
    mqtt::{self, client::EventPayload},
    tls::X509,
};
use esp_idf_sys as sys;
use tokio::sync::Notify;

use crate::*;

const TOPIC_ALL_DISPLAYS: &str = "esp32clock-all-displays";
const TOPIC_ALL_MSG: &str = "esp32clock-all-msg";
const RETRY_DELAY: Duration = Duration::from_secs(30);
/// A TLS handshake runs on this stack.
const TASK_STACK_BYTES: usize = 8 * 1024;

pub async fn run_mqtt(state: Arc<Pin<Box<MyState>>>) -> anyhow::Result<()> {
    if state.ap_mode || !state.config.mqtt_enable {
        info!("MQTT is disabled.");
        // we cannot return, otherwise tokio::select in main() will exit
        loop {
            sleep(Duration::from_secs(3600)).await;
        }
    }

    loop {
        // we wait for WiFi and NTP to settle
        if *state.wifi_up.read().await && clock_is_set() {
            break;
        }
        sleep(Duration::from_secs(10)).await;
    }

    let config = &state.config;
    let tls = broker::tls(&config.mqtt_url).unwrap_or_default();
    // ESP-IDF keeps a pointer to the certificate. It stays the same until a restart, so leaking it once does no harm.
    let server_certificate = (tls && config.mqtt_verify && !config.mqtt_ca.is_empty())
        .then(|| CString::new(config.mqtt_ca.as_str()).ok())
        .flatten()
        .map(|pem| X509::pem(Box::leak(pem.into_boxed_c_str())));
    let crt_bundle_attach: Option<unsafe extern "C" fn(*mut c_void) -> sys::esp_err_t> =
        match (tls && server_certificate.is_none(), config.mqtt_verify) {
            (false, _) => None,
            (true, true) => Some(sys::esp_crt_bundle_attach),
            (true, false) => Some(ota::skip_verification),
        };
    // A password without a username is not allowed in MQTT 3.1.1.
    let username = Some(config.mqtt_username.as_str()).filter(|username| !username.is_empty());
    let password = username.and(Some(config.mqtt_password.as_str()).filter(|password| !password.is_empty()));

    loop {
        let myid = state.myid.read().await.clone();
        let unchecked = if tls && !config.mqtt_verify {
            ", without checking its certificate"
        } else {
            ""
        };
        info!("MQTT: connecting to {} as {myid}{unchecked}", config.mqtt_url);

        match mqtt::client::EspAsyncMqttClient::new(
            &config.mqtt_url,
            &mqtt::client::MqttClientConfiguration {
                client_id: Some(&myid),
                username,
                password,
                server_certificate,
                crt_bundle_attach,
                keep_alive_interval: Some(Duration::from_secs(100)),
                // The client connects again by itself.
                reconnect_timeout: Some(RETRY_DELAY),
                task_stack: TASK_STACK_BYTES,
                ..Default::default()
            },
        ) {
            Ok((client, conn)) => {
                let connected = Notify::new();
                tokio::select! {
                    () = Box::pin(subscribe(&state, client, &connected)) => {}
                    () = Box::pin(event_loop(&state, conn, &connected)) => {}
                }
                state.mqtt_online.store(false, Relaxed);
                error!("MQTT client stopped, starting it again soon");
            }
            Err(error) => error!("Could not start the MQTT client: {error}"),
        }
        sleep(RETRY_DELAY).await;
    }
}

/// Subscribes after every connect, since the broker forgets the subscriptions when a connection ends.
///
/// This must not wait for anything in `event_loop()`: the client holds its lock until that has handled an event.
async fn subscribe(state: &MyState, mut client: mqtt::client::EspAsyncMqttClient, connected: &Notify) {
    loop {
        connected.notified().await;
        let myid = state.myid.read().await.clone();
        for topic in [TOPIC_ALL_MSG, TOPIC_ALL_DISPLAYS, &myid, &state.config.mqtt_topic] {
            if topic.is_empty() {
                continue;
            }
            match client.subscribe(topic, mqtt::client::QoS::AtLeastOnce).await {
                Ok(_) => info!("MQTT: subscribed to {topic}"),
                Err(error) => error!("MQTT: could not subscribe to {topic}: {error}"),
            }
        }
    }
}

/// Runs until the client is closed.
async fn event_loop(state: &MyState, mut conn: mqtt::client::EspAsyncMqttConnection, connected: &Notify) {
    let temp_topic = &state.config.mqtt_topic;

    while let Ok(notification) = Box::pin(conn.next()).await {
        debug!("MQTT recvd: {:?}", notification.payload());

        match notification.payload() {
            EventPayload::Connected(_) => {
                info!("MQTT: connected, {} bytes of memory free", unsafe {
                    sys::esp_get_free_heap_size()
                });
                state.mqtt_online.store(true, Relaxed);
                connected.notify_one();
            }
            EventPayload::Disconnected => {
                // Also follows every failed attempt to connect.
                warn!("MQTT: not connected, trying again in {} s", RETRY_DELAY.as_secs());
                state.mqtt_online.store(false, Relaxed);
            }
            EventPayload::Error(error) => error!("MQTT: {error}"),
            _ => {}
        }

        if let EventPayload::Received {
            id: _,
            topic: Some(topic),
            data,
            details: _,
        } = notification.payload()
        {
            debug!("Rcvd topic: {topic}");
            Box::pin(state.pulse_led(Duration::from_millis(300))).await.ok();

            if topic == temp_topic {
                match serde_json::from_slice::<Temperature>(data) {
                    Err(e) => {
                        error!("Temp JSON error: {e}");
                    }
                    Ok(t) => {
                        info!("Got temp: {t:?}");
                        *state.temp.write().await = t.temperature;
                        *state.temp_t.write().await = utc_now().as_second();
                    }
                }
                continue;
            }

            if state.config.display_shutoff_enable && topic == TOPIC_ALL_DISPLAYS {
                match serde_json::from_slice::<DisplayEnabled>(data) {
                    Err(e) => {
                        error!("Display JSON error: {e}");
                    }
                    Ok(d_enabled) => {
                        info!("Got display command: {d_enabled:?}");
                        *state.display_enabled.write().await = d_enabled.state;
                    }
                }
                continue;
            }

            // all other topics are considered as incoming message

            match serde_json::from_slice::<MyMessage>(data) {
                Err(e) => {
                    error!("Msg JSON error: {e}");
                }
                Ok(m) => {
                    info!("Got msg: {m:?}");
                    *state.msg.write().await = Some(m.msg);
                }
            }
        }
    }
}
// EOF
