//! Blue VO!CE (processamento de voz da Logitech) sem o G HUB.
//!
//! - [`params`]: parâmetros do APO, conversões de unidade e presets;
//! - [`micopt`]: carrega a DLL do APO e chama o DSP (MicOpt);
//! - [`engine`]: blocos de 256 amostras, FIFO e crossfade ao trocar parâmetros;
//! - `audio` (Windows): captura do microfone e saída para um cabo virtual.

// Fora do Windows só os testes usam o motor e a DLL (o áudio é só Windows).
#![cfg_attr(not(windows), allow(dead_code))]

pub mod engine;
pub mod micopt;
pub mod params;

#[cfg(windows)]
pub mod audio;
