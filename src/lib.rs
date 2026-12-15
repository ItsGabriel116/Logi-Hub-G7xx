//! Logi Hub: biblioteca de controle de periféricos Logitech (G733, G703) via HID++ 2.0, sem o G HUB.
//!
//! É usada por dois programas: a CLI (`logihub.exe`, em `main.rs`) e o app desktop (`desktop/src-tauri`),
//! que chama [`cli::run_captured`] no próprio processo em vez de abrir um `logihub.exe` a cada comando.
//!
//! Port em Rust do projeto g733-control, de Felipe Romani (MIT).

pub mod bluevoice;
pub mod cli;
pub mod eq;
pub mod eq_apo;
pub mod g733;
pub mod hidpp;
pub mod hub;
pub mod lights;
pub mod mouse;
pub mod mouse_cli;
pub mod output;
#[allow(dead_code)]
pub mod roles;
pub mod startup;
pub mod toast;
pub mod update;
pub mod voice;
pub mod watch;
pub mod winsys;
