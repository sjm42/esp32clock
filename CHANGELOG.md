# Changelog

Firmware, hardware, API, and build changes for ESP32 Clock, newest first. Historical dates mark version changes in
`Cargo.toml`. The entries include relevant follow-up commits made while those versions were current and summarize
routine dependency maintenance.

## Unreleased

## 3.2.0 — 2027-01-01

- The web UI has the look of `esp32temp`, including its dark mode, with the settings grouped into cards.
- With an admin token set, the Settings and Manage tabs and the message form appear only after unlocking.
- Password and token fields have a button that shows their content. Saved passwords are fetched only when asked for,
  from the new `GET /api/v1/settings/secrets`, which needs an admin token to be set. Set one on every clock: without it,
  anyone on the network can set a token of their own and then read the passwords.
- MQTT can log in with a username and password, and supports `mqtts://`. The broker's certificate is checked against the
  public CAs or a saved CA certificate, or not at all if the check is turned off. The new settings are `mqtt_username`,
  `mqtt_password`, `mqtt_ca`, and `mqtt_verify`, and the status has `mqtt_online`, `mqtt_tls`, and `mqtt_verified`.
- Fixed MQTT staying silent after the broker restarted or the connection broke. The clock connected again but did not
  subscribe again, and received nothing until it was restarted.
- Removed support for the DS18B20 temperature sensor, with the settings `sensor_enable` and `sensor_topic` and the
  status fields `sensor_enabled` and `sensor_temperature_c`. Requests that change these settings are refused. GPIO 10
  is free.
- Settings are saved in a new format. Those of older firmware carry over, and stay in place for a return to it. Changes
  made with this version are then lost, such as a new WiFi password.

## 3.1.0 — 2027-01-01

- Firmware updates from a URL work over HTTPS too. The clock checks the server against the public CAs, or against a CA
  certificate given with the URL. The check can be skipped for one download, for self-signed servers. In the API these
  are `ca_pem` and `insecure` of `POST /api/v1/firmware/url`. The first update to this version still needs a plain
  `http://` URL or a file upload, as the version being replaced does the download.
- `libc` is no longer held at 0.2.191. `esp-idf-sys` 0.39.1 builds with the current version.

## 3.0.6 — 2027-01-01

- Updated dependencies, including the ESP-IDF Rust crates (`esp-idf-svc` 0.54.3) and jiff 1.2.

## 3.0.5 — 2026-12-31

- The build needs no git checkout, and no longer runs `git` for values that the firmware never used.
- Replaced the unmaintained date and time library chrono with jiff. Only the sunrise and sunset calculation still needs
  chrono.

## 3.0.4 — 2026-12-31

- A new logo in the style of `esp32multical21` and `esp32temp`: a clock face with a ring of red LEDs. It is the browser
  tab icon, served from `/logo.svg` and `/favicon.ico`, and appears in the header of the web UI.
- The admin token can be as short as 8 characters. The minimum was 16. Existing tokens keep working.

## 3.0.3 — 2026-12-31

- OTA updates pause briefly after each flash sector, so that writing the image no longer starves the display, the web
  server, and the idle task, which triggered the task watchdog. The version being replaced does the writing, so the
  update that installs this fix can still log watchdog warnings.
- The Manage tab moved from `/maintenance` to `/manage`, to match its name. Update any bookmarks.
- The serial log is quieter. It no longer lists page loads and status polls, only HTTP requests that may change
  something. The repeated lines about daylight, sensor polling, MQTT topics, and the start of each ping are gone too.

## 3.0.2 — 2026-12-31

- USB flashing follows the `esp32temp` workflow. Set `ESPFLASH_PORT` to choose the device, use `./flash` for MAX7219
  or `./flash ws2812` for WS2812, and open the serial monitor separately. Pass `--erase` for a full flash erase,
  including saved settings. The default flash preserves settings and installs the rollback bootloader.
- Updated the ESP-IDF Rust crates so the WiFi driver sets the task stack size required by ESP-IDF 6.1.1. This fixes
  a startup reboot loop after WiFi task creation failed with `ESP_ERR_NO_MEM`.
- The Device card on Overview shows the firmware version, active OTA slot, bootloader rollback support, and memory
  details. The Manage tab holds firmware, restart, and reset controls. Update progress appears on every tab.

## 3.0.1 — 2026-12-31

### Upgrading from 2.x

- Start the upgrade from the existing web UI with a plain `http://` firmware URL. Choose `firmware.bin` for MAX7219
  or `firmware_ws2812.bin` for WS2812. Version 2's updater accepts both builds, so check the display type before flashing.
- Saved 2.x settings carry over. Existing HTTP clients need to switch to the [versioned REST API](README.md#rest-api).
- Automatic rollback requires one USB flash with `./flash` or `./flash_ws2812` to install the new bootloader.
  The USB flash preserves settings. Check the `rollback` field in `/api/v1/status` to see whether it is available.

### Added

- A browser file upload joins OTA updates from a plain HTTP URL. The clock displays progress as a percentage when
  the image size is known, or in KiB otherwise.
- With the new bootloader, an updated image is confirmed after the clock connects to the network and starts its HTTP
  listener. A restart before confirmation, including after a 90-second connection timeout, rolls back to the previous image.
- The web UI opens a searchable list of worldwide IANA zones as you type. Choose a suggestion by keyboard or pointer,
  or enter a POSIX TZ rule directly. The generated table represents each zone as a single recurring rule.
- `./test_host` runs the Latin-9 encoder, time-zone, and firmware-version comparison tests without ESP hardware.

### Changed

- Replaced the legacy HTTP endpoints and server-rendered settings page with `/api/v1` and a static web UI. The API
  supports partial settings updates, messages, firmware updates, restart, and factory reset. The web UI has Overview,
  Settings, and Maintenance tabs. Public status includes local time, temperature readings, display and network state,
  firmware, and update progress.
- Added optional bearer-token authentication for settings and commands, with Unlock and Lock controls in the web UI.
  Settings report whether a WiFi password is set. Commands require the expected content type, including raw binary
  for firmware uploads.
- OTA validates chip and project identifiers, display backend, version, and image integrity. An explicit override
  permits installing an older version. During an update, the API keeps status available and returns HTTP 503 for
  other requests.
- Expanded settings storage to 1 KiB under a new NVS key, with a fallback to the 2.x record. Unreadable records are
  left intact until new settings are saved.
- Updated ESP-IDF to v6.1.1 and pinned the managed MQTT component to the 1.1 series to avoid a keepalive event that
  crashes the current Rust MQTT wrapper.

## 2.5.1 — 2026-12-25

- Refreshed the dependency lockfile and bumped the firmware version.

## 2.5.0 — 2026-10-12

- Improved WiFi recovery after a disconnect or DHCP timeout. The gateway watchdog checks that the connection is
  still the same before restarting the clock. SNTP stays active for periodic resynchronization. Startup and task
  failures now log their errors before restarting the clock.
- Released the message lock before scrolling so the API can accept another message during an animation. Replaced the
  general-purpose display encoder with a compact Latin-9 implementation that preserves Finnish characters, the euro
  sign, and decimal references for unsupported characters. Added host tests for the encoder.
- Increased the NVS settings buffer from 256 to 512 bytes while retaining the existing format. Settings larger than
  256 bytes can exceed the old firmware's read buffer after a downgrade.
- Limited HTTP request bodies to 8 KiB and improved JSON errors for malformed requests and OTA failures. Successful
  settings saves and OTA updates wait two seconds before rebooting so the client can receive the response.
- Updated ESP-IDF to v6.1 and moved to the managed Espressif MQTT component. Reduced unused HTTP dependencies and
  documented OTA slot-size checks. The WS2812 build now writes `firmware_ws2812.bin`.

## 2.3.1–2.3.6 — 2026-04-15 to 2026-09-03

- 2.3.1 and 2.3.2 updated versions and dependencies and clarified the two display build and validation workflows.
- 2.3.3 adjusted the clock text alignment. The June documentation update added dependency maintenance guidance.
- 2.3.4 simplified WS2812 pixel-buffer handling.
- 2.3.5 switched the project to Espressif's `esp` Rust toolchain and documented installation with `espup`.
  2.3.6 was a maintenance version bump.

## 2.3.0 — 2026-04-06

- Added a working WS2812 RGB backend for a 64×8 display made from two 8×32 panels, driven by the ESP32-C3 RMT peripheral
  on GPIO7. Added `./flash_ws2812` and `./make_ota_image_ws2812`.
- MAX7219 is the default backend. Builds select exactly one of `max7219` and `ws2812`.

## 2.2.0 — 2026-04-03

- A short press of the setup button restarts into a one-shot WiFi access point named `esp32clock`. The configuration
  page is available at `http://10.42.42.1/`. Hold the button to start the factory-reset countdown.
- Setup mode uses daytime brightness and a slower IP address marquee. MQTT, sensor scanning and polling, and the
  ping watchdog are disabled in this mode.
- Added a status LED on GPIO8 for setup, button feedback, and network and sensor activity. Moved the optional
  DS18B20 data line from GPIO8 to GPIO10.

## 2.1.2–2.1.5 — 2026-03-15 to 2026-03-28

- 2.1.2 pinned the ESP Rust crate versions, moved to ESP-IDF v5.5.3, and updated sunrise handling for days without
  a sunrise or sunset event.
- 2.1.3 disabled WiFi modem power saving after association to improve connection stability.
- 2.1.4 moved the JavaScript, CSS, and favicon to `static/` and embedded them as gzip-compressed assets.
- 2.1.5 updated ESP-IDF to v5.5.4.

## 2.1.0–2.1.1 — 2026-02-19 to 2026-02-22

- 2.1.0 improved settings validation and added consistent JSON feedback for settings, messages, and firmware updates.
  OTA download and flash failures return errors, and a successful update responds before rebooting. Renamed the image
  builder to `./make_ota_image` and documented the build, flash, and validation workflow.
- 2.1.1 added a responsive settings page with inline progress and error messages, an OTA confirmation prompt, and a live
  uptime readout backed by `GET /uptime`.

## 2.0.9–2.0.10 — 2026-02-15 to 2026-02-16

- Updated the hardware, HTTP API, and MQTT documentation to cover OTA, the DS18B20 sensor, display commands, and the
  gateway watchdog. Set repository-wide Rust formatting rules.
- Updated ESP-IDF to v5.4.3 in 2.0.10.

## 2.0.0–2.0.8 — 2025-10-20 to 2025-10-25

- 2.0.0 added OTA updates from an HTTP URL through the web UI and `POST /fw`, with two application slots and a
  firmware image builder. Renamed `/conf` and `/reset_conf` to `/config` and `/reset_config`. Reduced image size
  through size-oriented optimization and a build-time time-zone filter that defaults to Europe.
- 2.0.2–2.0.6 refined image generation and slot handling, showed the active slot on the settings page, and fixed
  settings form submission. The image builder uses the device's partition table.
- 2.0.7–2.0.8 updated asynchronous settings and message submission, propagated HTTP download errors, and switched
  API request counting to an atomic counter. The device identifier uses the `esp32clock-` prefix.

## 1.8.0–1.8.1 — 2025-09-14

- Added optional MQTT display on/off control on `esp32clock-all-displays` with an animated shutoff, and made zero
  the default night brightness. 1.8.1 fixed saving the display shutoff checkbox from the web UI.

## 1.7.0–1.7.5 — 2024-12-30 to 2025-07-27

- 1.7.1 made day and night brightness configurable through the web UI and API.
- 1.7.2 adapted the WiFi interface setup to the updated ESP network API.
- 1.7.3 adopted Rust 2024, ESP-IDF v5.3.3, and the updated sunrise library. 1.7.4 moved to ESP-IDF v5.4.2, and
  1.7.5 documented the version constraints around ESP-IDF and its application descriptor macro.

## 1.6.0–1.6.1 — 2024-11-24 to 2024-12-17

- Added optional DS18B20 support on GPIO8, including 1-Wire discovery, periodic temperature reads, and publishing
  temperature JSON to a configurable MQTT topic.
- 1.6.1 changed the default WiFi password to empty for open networks and switched from `sunrise-next` back to `sunrise`.

## 1.4.0–1.5.0 — 2024-10-29 to 2024-11-24

- 1.4.0 added WPA2 Enterprise configuration. 1.4.1 completed enterprise association and selected open authentication
  when the WiFi password was empty.
- 1.4.2 set WPA2/WPA3 Personal as the default for password-protected personal networks. 1.5.0 was a maintenance version bump.

## 1.3.0–1.3.5 — 2024-09-12 to 2024-10-22

- 1.3.0 moved the web form scripts into a standalone JavaScript file and updated ESP-IDF to v5.3. 1.3.1 renamed the
  MQTT settings to `mqtt_enable` and `mqtt_topic` and updated the web form to match.
- 1.3.2 added a gateway ping watchdog that restarts the clock on a failed health check.
- 1.3.3 exposed the firmware version in the startup log and web UI. 1.3.4 increased the MQTT retry delay after an error.
  1.3.5 updated ESP-IDF to v5.3.1.

## 1.2.3–1.2.8 — 2024-04-03 to 2024-07-05

- Added instant messaging to the web UI in 1.2.3 and restart timeouts for WiFi connection and NTP synchronization
  in 1.2.4. Continued experimental WS2812 testing in 1.2.5 and adjusted the Rust toolchain pin in 1.2.6.
- 1.2.7 used local sunrise and sunset times for day/night brightness, based on configurable latitude and longitude.
  It also updated ESP-IDF to v5.2.2. 1.2.8 cleaned up the display loop and its brightness handling.

## 1.1.0–1.2.2 — 2024-03-22 to 2024-03-24

- 1.1.0 added a browser settings form, an experimental WS2812 path, and ESP-IDF v5.2.1.
- 1.2.0 added primary and secondary DNS for static IPv4. 1.2.1 cleared those settings when DHCP was selected.
  1.2.2 refreshed dependencies.

## 0.5.0–0.5.3 — 2024-02-28 to 2024-02-29

- Replaced automatic factory reset after repeated connection failures with a physical long-press reset on GPIO9 and
  an on-display countdown. Subsequent changes made the reset available while waiting for WiFi or NTP, and updated
  the platform to ESP-IDF v5.2.

## 0.4.0–0.4.9 — 2024-02-04 to 2024-02-18

- Added configurable IANA time zones in 0.4.0, HTTP instant messages via `POST /msg` in 0.4.2, and the time-zone list
  via `GET /tz` in 0.4.3.
- Adjusted brightness and time, date, and temperature formatting and animations across the early patches. 0.4.8
  waited for SNTP synchronization at startup and added a recovery reboot for stale MQTT temperature readings.

## 0.1.0–0.3.0 — 2024-02-01 to 2024-02-04

- The initial ESP32-C3 prototype drove a MAX7219 matrix, supported DHCP and static IPv4, and stored settings with a
  CRC in flash. The first HTTP API read, saved, and reset settings. 0.1.1 added an NTP-synchronized clock and an
  animated date, initially in Helsinki time.
- Added outdoor temperature from MQTT, followed by a MAC-derived device ID in 0.2.0. 0.3.0 added MQTT instant messages
  and English and Finnish display localization.
