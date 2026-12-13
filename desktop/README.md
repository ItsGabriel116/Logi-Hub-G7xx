# Logi Hub — interface desktop

Aplicação desktop em Tauri 2 para controlar periféricos Logitech sem G HUB.

- ui/: interface visual em HTML, CSS e JavaScript.
- src-tauri/: janela Tauri e comandos nativos em Rust.
- O backend chama o executável logihub.exe, mantendo a lógica HID++ e Blue VO!CE no projeto principal.

## Compilação no Windows

1. Instale os pré-requisitos do Tauri 2: Rust stable, Microsoft C++ Build Tools e WebView2 Runtime.
2. Na raiz do repositório (é um workspace Cargo): `cargo build --release --workspace`.
3. `logihub-desktop.exe` e `logihub.exe` saem juntos em `target/release/`; mantenha-os lado a lado.

O app chama a biblioteca `logihub` no próprio processo (comandos curtos, como status e ajustes), em vez de abrir um
`logihub.exe` a cada consulta. Só os processos que ficam em segundo plano (luzes, Blue VO!CE, aviso de DPI) ainda
são iniciados a partir do `logihub.exe`, cada um com o nome da sua função.

A DLL original da Logitech não é incluída e precisa estar disponível localmente.

## Estado desta etapa

Esta é a primeira versão da interface e da ponte com a CLI. Blue VO!CE, presets, efeitos e iluminação usam os comandos existentes. Medidores em tempo real, presets personalizados, importação/exportação e páginas avançadas do equalizador serão conectados em etapas seguintes.
