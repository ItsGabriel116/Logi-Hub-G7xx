//! Logi Hub (logihub): controle de periféricos Logitech (G733, G703) via HID++ 2.0, sem o G HUB.
//!
//! Port em Rust (CLI) do projeto g733-control, de Felipe Romani (MIT).

mod bluevoice;
mod cli;
mod eq;
mod g733;
mod hidpp;
mod hub;
mod lights;
mod mouse;
mod mouse_cli;
#[allow(dead_code)]
mod roles;
mod startup;
mod toast;
mod watch;
mod voice;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(cli::run(args));
}
