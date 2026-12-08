# G733 Control — interface desktop

Aplicação desktop em Tauri 2 para controlar o projeto G733 sem G HUB.

- ui/: interface visual em HTML, CSS e JavaScript.
- src-tauri/: janela Tauri e comandos nativos em Rust.
- O backend chama o executável g733.exe, mantendo a lógica HID++ e Blue VO!CE no projeto principal.

## Compilação no Windows

1. Instale os pré-requisitos do Tauri 2: Rust stable, Microsoft C++ Build Tools e WebView2 Runtime.
2. Na raiz, compile o backend atual com cargo build --release.
3. Compile a interface com cargo build --release --manifest-path desktop/src-tauri/Cargo.toml.
4. Mantenha g733.exe ao lado de g733-desktop.exe.

A DLL original da Logitech não é incluída e precisa estar disponível localmente.

## Estado desta etapa

Esta é a primeira versão da interface e da ponte com a CLI. Blue VO!CE, presets, efeitos e iluminação usam os comandos existentes. Medidores em tempo real, presets personalizados, importação/exportação e páginas avançadas do equalizador serão conectados em etapas seguintes.
