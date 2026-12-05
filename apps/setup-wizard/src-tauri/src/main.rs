// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Binary entry point for `atp-setup-wizard.exe` (delegates to `atp_setup_wizard_lib::run`).

fn main() {
    atp_setup_wizard_lib::run();
}
