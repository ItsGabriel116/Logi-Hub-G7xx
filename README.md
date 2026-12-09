# Logi Hub — controle de periféricos Logitech G (G733, G703) sem G HUB, para Windows

Port em Rust (somente linha de comando) do projeto
[felipearomani/g733-control](https://github.com/felipearomani/g733-control)
(MIT, © Felipe Romani). Fala HID++ 2.0 direto com o dongle LIGHTSPEED:
luzes, equalizador, sidetone, auto-desligar e bateria.

O protocolo vem do HeadsetControl, Solaar e libratbag (créditos do projeto original).

## Desligar o LED de vez

1. Feche o G HUB (ele também escreve no fone e pode sobrescrever).
2. Com o dongle no PC e o fone ligado:

```
g733 lights off
```

Isso grava na memória do fone. Para testar: desligue e ligue o fone e depois
use o dongle no celular. Para só experimentar, sem gravar: `g733 lights off --temp`.

## Mouse G703

```
g733 mouse                  status: conexão, DPI, níveis, taxa e bateria (--json para scripts)
g733 mouse dpi [valor]      lê ou define o DPI ao vivo e mostra o aviso do Windows
g733 mouse rate [hz]        taxa de relatório
g733 mouse levels [d1,..,d5] [--default N] [--shift N]   níveis de DPI do botão (gravados no mouse)
g733 mouse led [off | static <cor> | breathe <cor> | cycle] [--zone principal|logo|todas]
g733 mouse buttons                                   lista a ação de cada botão (normal e G-Shift)
g733 mouse button 4 dpi-up [--shift]                muda um botão; vários de uma vez: 4=dpi-up 5:shift=key:ctrl+c
g733 mouse restore          devolve as cópias feitas antes da 1ª gravação (%APPDATA%\g733\backups\mouse)
g733 mouse watch [--background]   avisa cada troca de DPI (botão do mouse ou programa)
g733 mouse install | uninstall    monitor junto com o Windows
g733 mouse toast [dpi]      testa o aviso sem o mouse
g733 mouse info | raw ...   diagnóstico HID++
```

Protocolo portado do Lghub (`mouse.py`, `osd.py`): DPI 0x2201, taxa 0x8060, perfis 0x8100
(níveis de DPI e LED são gravados no perfil ativo, com cópia de segurança e conferência), bateria 0x1000/0x1001/0x1004. Funciona pelo receptor LIGHTSPEED ou pelo cabo.
**Gravar na memória do mouse (níveis de DPI, LED, restore) só é liberado com o mouse no cabo**, com o
layout de perfil conhecido (formato 3) e depois de validar o perfil lido. Use `--dry-run` para ver
quais bytes mudariam. Gravar pelo receptor já travou um G703 em teste real.
O aviso usa um PowerShell 5.1 em segundo plano (sem dependências). **Não foi testado em um
G703 real nem em um Windows real**; se algo falhar, rode `g733 mouse info` e
`G733_HID_TRACE=1 g733 mouse` e compare com o resultado.

## Compilar no Windows

```
winget install Rustlang.Rustup        (ou baixe em https://rustup.rs)
cargo build --release
```

O executável fica em `target\release\g733.exe`. Não precisa de compilador C:
no Windows o crate `hidapi` usa o backend nativo (`windows-native`).

## Uso

```
g733 status | info | battery
g733 lights [off | static <cor> | breathe <cor> | cycle] [--zone logo|faixas|todas] [--brightness 0-100] [--period ms] [--temp]
g733 sidetone [0-100]
g733 eq [presets | preset <nome> | set g1,g2,... | flat]
g733 autooff [minutos]
g733 raw <feature> <fn> [bytes...]     (avançado: envia HID++ cru ao fone)
```

Rode `g733 help` para a lista completa. Os comandos aceitam nomes em inglês e português.

## Diferenças em relação ao original

- Não tem a interface interativa (TUI), só a CLI.
- Saída somente em português (as cores e os comandos aceitam os dois idiomas).
- A leitura é síncrona, sem threads em segundo plano (basta para a CLI).
- Se o Windows listar mais de uma coleção HID na página 0xFF43, prefere a de usage 0x0202.
- `--brightness` fora de 0-100 dá erro em vez de ser limitado em silêncio.

## O que foi testado

- 32 testes automatizados (`cargo test`), incluindo vetores reais de G733 copiados dos
  testes do projeto original (bateria, firmware, equalizador, parâmetros de efeito) e um
  fone simulado conferindo os bytes enviados, como a flag de gravação na flash.
- `cargo clippy` sem avisos; compila para `x86_64-pc-windows-msvc` e `x86_64-pc-windows-gnu`.
- **Não foi executado em um G733 real nem em um Windows real.**

## Licença

MIT, a mesma do projeto original (veja `LICENSE`).

## Diagnóstico HID++ (Windows)

Para investigar respostas ausentes ou erros do dongle, use as variáveis de ambiente
no PowerShell antes de executar o comando:

```powershell
$env:G733_HID_TRACE = "1"
$env:G733_HID_TIMEOUT_MS = "5000"
.\g733.exe raw 8070 8 01 01
```

- `G733_HID_TRACE=1` registra no terminal os relatórios HID enviados e recebidos,
  inclusive respostas descartadas, tamanho, tempo decorrido e erros HID++.
- `G733_HID_TIMEOUT_MS` define o timeout em milissegundos, aceitando valores de
  800 a 10000. O padrão agora é 2500 ms.
- As variáveis afetam apenas a execução atual do processo; não são gravadas no
  headset nem no Windows.

Para desativar o diagnóstico na sessão atual:

```powershell
Remove-Item Env:G733_HID_TRACE -ErrorAction SilentlyContinue
Remove-Item Env:G733_HID_TIMEOUT_MS -ErrorAction SilentlyContinue
```

O modo de diagnóstico não altera os parâmetros HID++ enviados nem tenta mudar
as configurações do headset por conta própria.
