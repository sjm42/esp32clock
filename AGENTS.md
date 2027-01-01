# Repository Guidelines

## Project Structure & Module Organization
- `src/bin/esp32clock.rs`: firmware entrypoint and task orchestration.
- `src/*.rs`: core modules (`clock`, `display`, `wifi`, `mqtt`, `apiserver`, `config`, `state`, `broker`, `ota`, `timezone`, `version`, `font`, `ws2812`).
- `static/`: web UI served by the API server (`index.html`, `form.js`, `index.css`, `logo.svg`). It uses only the REST API.
- `src/zones.rs`: generated time zone table. Update with `./make_zones.py > src/zones.rs`.
- `pics/`: hardware/demo images for docs.
- Build and platform config: `Cargo.toml`, `.cargo/config.toml`, `build.rs`, `partitions.csv`, `sdkconfig.defaults`.

## Build, Test, and Development Commands
- `cargo build -r`: build release firmware for the configured ESP target.
- `./flash`: build and flash the MAX7219 firmware to `ESPFLASH_PORT`. Pass `--erase` to clear all flash, including settings.
- `./flash ws2812` or `./flash_ws2812`: build and flash the WS2812 firmware with the same options.
- `./test_host`: run the tests that need no hardware.
- `flash_runner`: runner for `cargo run`. It installs the rollback bootloader and opens the serial monitor.
- `./make_ota_image`: build and generate OTA artifact `firmware.bin`.
- `./make_ota_image_ws2812`: build and generate WS2812 OTA artifact `firmware_ws2812.bin`.
- `cargo clippy --all-targets`: lint the default MAX7219 build.
- `cargo clippy --all-targets --no-default-features --features esp32c3,ws2812`: lint the WS2812 build.
- `cargo fmt --check`: verify Rust formatting (`rustfmt.toml` enforces width/import grouping).
- `cargo fmt`: apply Rust formatting.
- `cargo outdated --root-deps-only`: check direct dependency releases.
- `cargo update --dry-run --verbose`: check compatible lockfile updates without changing `Cargo.lock`.

## Coding Style & Naming Conventions
- Rust 2024 edition; use idiomatic Rust (`snake_case` for functions/variables, `CamelCase` for types, `SCREAMING_SNAKE_CASE` for constants).
- Keep lines readable under the configured `max_width = 120`.
- Prefer small modules with clear responsibility; current hardware target is ESP32-C3 with MAX7219 by default, but the firmware can also target a WS2812 matrix backend.
- Exactly one display backend feature must be enabled: `max7219` or `ws2812`.
- Do not use `--all-features`; it enables both display backends and should fail by design.
- Run `cargo fmt` and both backend-specific `cargo clippy` commands before committing.

## Testing Guidelines
- The firmware has no unit-test harness (`harness = false` for the binary). Modules without ESP dependencies (`broker`, `latin9`, `timezone`, `version`) have tests that `./test_host` runs on the host.
- Treat validation as:
  - static checks: `cargo clippy --all-targets`, `cargo clippy --all-targets --no-default-features --features esp32c3,ws2812`, and `cargo fmt --check`
  - device smoke tests: `./flash` or `./flash_ws2812`, normal WiFi bring-up, short-press AP-mode entry, long-press factory reset, settings read/write, MQTT message handling, and display behavior.
- If adding tests later, place module tests near implementation (`mod tests`) and keep test names behavior-focused (for example, `loads_default_config_when_nvs_empty`).

## Commit & Pull Request Guidelines
- Follow the existing history style: short, imperative subjects (for example, `Update esp-idf`, `cargo update`, `Fix MQTT reconnect loop`).
- Keep commits focused (one concern per commit).
- PRs should include:
  - what changed and why
  - hardware/feature flags used for validation
  - manual test evidence (serial logs, API calls, or screenshots for UI changes)
  - linked issue(s) when applicable

## Changelog

- Update [`CHANGELOG.md`](CHANGELOG.md) under `Unreleased` in the same change as any user-visible feature, fix,
  compatibility change, or change to the API, hardware setup, build, or upgrade workflow.
- Base each entry on the code and documentation diff. Describe what changed for the user and include any required
  migration steps, wiring changes, or compatibility limits.
- Group related changes and routine dependency refreshes. Record platform or dependency updates when they affect
  firmware behavior, build requirements, or compatibility.
- When preparing a release, move the pending entries into a section with the version from `Cargo.toml` and the release
  date in `YYYY-MM-DD` format. Keep `Unreleased` at the top and prior versions in newest-first order.

## Security & Configuration Tips
- Do not commit real WiFi/MQTT credentials.
- `Stored` and `MyConfig` field order is the NVS format of `cfg_v3`. Put new settings under a new NVS key, or convert as `OldStored` does for `cfg_v2` and `cfg`, and keep reading the old ones: a failed read loses the WiFi credentials of a remote clock. Never change `OldConfig`.
- Nothing in `mqtt.rs` may wait for the MQTT client inside `event_loop()`, which would deadlock.
- Every request that changes something must check the admin token and the content type (`admin_json()`), which keeps other web sites out.
- `GET /api/v1/settings` never returns secrets. Only `/api/v1/settings/secrets` does, and only once an admin token is set. Name new secrets in `SECRETS`, and mark their fields on the page with `data-secret`.
- `static/` follows the look of `web/` in `esp32temp`.
- `FW_PROJECT` tells the images of the display backends apart. Do not change it, or devices refuse the update.
- `insecure` skips the certificate check for one firmware download, and `mqtt_verify` for MQTT, through a per-connection hook in `src/ota.rs`. Keep `CONFIG_ESP_TLS_SKIP_SERVER_CERT_VERIFY` off, since it affects every TLS client.
- Nothing may restart the device while `state.updating` is set, except the update itself and the button.
- Use environment variables (`WIFI_SSID`, `WIFI_PASS`, `API_PORT`, `MCU`, `ESP_IDF_VERSION`, `CRATE_CC_NO_DEFAULTS`) for local overrides.
- Keep ESP-IDF version changes deliberate; verify compatibility before upgrading pinned versions.
- Keep `esp-idf-hal`, `esp-idf-svc`, `esp-idf-sys`, `embedded-svc`, and the pinned `ESP_IDF_VERSION` aligned when making platform dependency updates.
- Current ESP32-C3 pin mapping:
  - MAX7219 build: GPIO0/1/2 = SPI CLK/CS/DIN
  - WS2812 build: GPIO7 = data output
  - GPIO8 = status LED
  - GPIO9 = setup/reset button
- In AP mode the firmware should keep only setup-relevant behavior active: web UI, AP networking, display status, and explicit reset flows. MQTT and ping watchdog logic should remain disabled there.
