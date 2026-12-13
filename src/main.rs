//! Logi Hub (logihub): CLI de controle de periféricos Logitech (G733, G703) via HID++ 2.0, sem o G HUB.
//!
//! Port em Rust (CLI) do projeto g733-control, de Felipe Romani (MIT). Toda a lógica está na biblioteca
//! (`lib.rs`), compartilhada com o app desktop.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(logihub::cli::run(args));
}
