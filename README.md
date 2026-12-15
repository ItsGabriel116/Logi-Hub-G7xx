# Logi Hub — controle de periféricos Logitech G (G733, G703) sem G HUB, para Windows

Port em Rust do projeto [felipearomani/g733-control](https://github.com/felipearomani/g733-control)
(MIT, © Felipe Romani), com o suporte ao mouse G703 e ao Blue VO!CE baseado no
[HolyJoey/Lghub](https://github.com/HolyJoey/Lghub) (MIT, © HolyJoey). Fala HID++ 2.0 direto com o
dongle LIGHTSPEED: luzes, equalizador, sidetone, auto-desligar, bateria, DPI e LED do mouse e Blue VO!CE.

> **Em teste.** O projeto ainda está sendo testado e não foi validado por completo em G733 e G703
> reais. Os comandos que gravam na memória do dispositivo (luzes, equalizador, níveis de DPI, LED e
> botões do mouse) podem se comportar de forma inesperada. Use por sua conta e risco; os comandos do
> mouse guardam cópia de segurança antes de gravar (`logihub mouse restore`).

## Desligar o LED de vez

1. Feche o G HUB (ele também escreve no fone e pode sobrescrever).
2. Com o dongle no PC e o fone ligado:

```
logihub lights off
```

Isso grava na memória do fone. Para testar: desligue e ligue o fone e depois
use o dongle no celular. Para só experimentar, sem gravar: `logihub lights off --temp`.

## Mouse G703

```
logihub mouse                  status: conexão, DPI, níveis, taxa e bateria (--json para scripts)
logihub mouse dpi [valor]      lê ou define o DPI ao vivo e mostra o aviso do Windows
logihub mouse rate [hz]        taxa de relatório
logihub mouse levels [d1,..,d5] [--default N] [--shift N]   níveis de DPI do botão (gravados no mouse)
logihub mouse led [off | static <cor> | breathe <cor> | cycle] [--zone principal|logo|todas]
logihub mouse buttons                                   lista a ação de cada botão (normal e G-Shift)
logihub mouse button 4 dpi-up [--shift]                muda um botão; vários de uma vez: 4=dpi-up 5:shift=key:ctrl+c
logihub mouse restore          devolve as cópias feitas antes da 1ª gravação (%APPDATA%\LogiHub\backups\mouse)
logihub mouse watch [--background]   avisa cada troca de DPI (botão do mouse ou programa)
logihub mouse install | uninstall    monitor junto com o Windows
logihub mouse toast [dpi]      testa o aviso sem o mouse
logihub mouse info | raw ...   diagnóstico HID++
```

Protocolo portado do Lghub (`mouse.py`, `osd.py`): DPI 0x2201, taxa 0x8060, perfis 0x8100
(níveis de DPI e LED são gravados no perfil ativo, com cópia de segurança e conferência), bateria 0x1000/0x1001/0x1004. Funciona pelo receptor LIGHTSPEED ou pelo cabo.
**Gravar na memória do mouse (níveis de DPI, LED, restore) só é liberado com o mouse no cabo**, com o
layout de perfil conhecido (formato 3) e depois de validar o perfil lido. Use `--dry-run` para ver
quais bytes mudariam. Gravar pelo receptor já travou um G703 em teste real.
O aviso usa um PowerShell 5.1 em segundo plano (sem dependências). Se algo falhar, rode
`logihub mouse info` e `LOGIHUB_HID_TRACE=1 logihub mouse` e compare com o resultado.

## Compilar no Windows

```
winget install Rustlang.Rustup        (ou baixe em https://rustup.rs)
cargo build --release --workspace
```

O projeto é um workspace Cargo: a CLI (`logihub.exe`) e a interface desktop (`logihub-desktop.exe`) saem juntas
em `target\release\`. Só a CLI: `cargo build --release`. Só a interface: `cargo build --release -p logihub-desktop`
(precisa do Microsoft C++ Build Tools e do WebView2 Runtime, como todo app Tauri 2). A interface usa a biblioteca
no próprio processo, mas ainda precisa do `logihub.exe` na mesma pasta para iniciar os processos em segundo plano
(luzes, Blue VO!CE, aviso de DPI). Não precisa de compilador C no backend HID: no Windows o crate `hidapi` usa o
backend nativo (`windows-native`).

Testes (rodam em qualquer sistema): `cargo test -p logihub`.

## Estrutura do projeto

```
Cargo.toml              workspace (versão e edição compartilhadas)
src/lib.rs              biblioteca `logihub`: toda a lógica
src/main.rs             CLI: só chama logihub::cli::run
src/cli.rs              comandos; `run_captured` roda um comando no próprio processo e devolve o texto
src/output.rs           macros out!/outln!/errln! (terminal na CLI, texto capturado no app)
src/winsys.rs           Windows nativo: chave Run (winreg), processos por PID, instância única, console
src/hidpp.rs, g733.rs, mouse.rs, eq.rs, lights.rs, bluevoice/...   protocolo e dispositivos
desktop/src-tauri/      app Tauri (usa a biblioteca); desktop/ui/ é a interface em HTML/CSS/JS
```

## Versões e releases

Cada pull request mergeado na `main` publica uma versão nova na aba **Releases** (workflow *Release Logi Hub*,
também disponível em Actions > Run workflow). As notas saem dos títulos dos PRs, agrupados pelos rótulos
(`enhancement`, `bug`, `documentation`; `ignore-for-release` tira o PR das notas), então vale escrever bons títulos
(há um modelo de PR em `.github/pull_request_template.md`). A numeração é `X.Y.Z` e sobe assim: o último número vai de 0 a 9;
ao passar de 9 ele volta a 0 e sobe o anterior (`1.3.9` → `1.4.0`, nunca `1.3.10`; `1.9.9` → `2.0.0`).
A primeira versão é a `1.0.0`. O workflow grava a versão em `Cargo.toml` e `Cargo.lock`, compila, cria a tag `vX.Y.Z`
e anexa o `.zip` (com `logihub.exe` e `logihub-desktop.exe`) e o `.sha256`. Mudanças só em documentação não geram versão.
A conta da versão está em `.github/scripts/version.py` (testes: `python -m unittest discover -s .github/scripts`).

## Atualizar o programa

O app desktop confere o último release do GitHub ao abrir (e a cada 6 horas) e mostra um aviso quando há versão
nova. Só depois da sua confirmação ele baixa o `.zip`, confere o SHA-256 publicado no release, troca
`logihub.exe` e `logihub-desktop.exe` (os antigos ficam como `.old` até a próxima abertura) e reinicia. As funções em
segundo plano (luzes, Blue VO!CE, aviso de DPI) são paradas na atualização e precisam ser ligadas de novo. Também há
**Configurações > Atualizações > Verificar agora**. Pela CLI: `logihub update` (só verifica) e `logihub update install`.
Se o Logi Hub estiver numa pasta que exige administrador (como Arquivos de Programas), a troca falha e nada é alterado:
use uma pasta sua. Sem acesso à internet, o app segue funcionando normalmente. Se a API do GitHub limitar as consultas
(60 por hora por IP sem login), a verificação avisa e tenta de novo depois.

## Assinatura de código e o aviso do SmartScreen

Os executáveis dos releases **não são assinados**, então o Windows SmartScreen pode mostrar "O Windows protegeu seu
computador" na primeira execução (Mais informações > Executar assim mesmo). Isso é esperado: não indica problema com o
arquivo, e dá para conferir a integridade comparando o SHA-256 do `.zip` com o arquivo `.sha256` do release
(`Get-FileHash arquivo.zip`). O app ao se atualizar baixa por código, então o Windows não marca o arquivo como baixado
da internet.

Quem quiser assinar os próprios builds: gere um certificado de assinatura de código, exporte como `.pfx`, converta para
base64 (`[Convert]::ToBase64String([IO.File]::ReadAllBytes("cert.pfx"))`) e cadastre em Settings > Secrets and variables >
Actions os segredos `WINDOWS_CERT_BASE64` e `WINDOWS_CERT_PASSWORD`. O workflow *Release Logi Hub* passa a assinar
`logihub.exe` e `logihub-desktop.exe` sozinho. Certificados de código comuns ainda dependem de reputação para sumir o aviso
do SmartScreen; os EV removem na hora.

## Uso

```
logihub status | info | battery
logihub lights [off | static <cor> | breathe <cor> | cycle] [--zone logo|faixas|todas] [--brightness 0-100] [--period ms] [--temp]
logihub sidetone [0-100]
logihub eq [presets | preset <nome> | set g1,g2,... | flat | install]
logihub autooff [minutos]
logihub raw <feature> <fn> [bytes...]     (avançado: envia HID++ cru ao fone)
```

Rode `logihub help` para a lista completa. Os comandos aceitam nomes em inglês e português.

## Diferenças em relação ao original

- Não tem a interface interativa (TUI), só a CLI.
- Saída somente em português (as cores e os comandos aceitam os dois idiomas).
- A leitura é síncrona, sem threads em segundo plano (basta para a CLI).
- Se o Windows listar mais de uma coleção HID na página 0xFF43, prefere a de usage 0x0202.
- `--brightness` fora de 0-100 dá erro em vez de ser limitado em silêncio.

## O que foi testado

- Testes automatizados (`cargo test`), incluindo vetores de G733 copiados dos testes do projeto
  original (bateria, firmware, equalizador, parâmetros de efeito) e um fone simulado conferindo
  os bytes enviados, como a flag de gravação na flash.
- Uso real em andamento no G733 e no G703 (veja o aviso no início): ainda não há garantia de
  que todos os comandos funcionem em todas as versões de firmware.

## Licença e créditos

MIT (veja `LICENSE`). Os avisos de copyright de terceiros estão em `LICENSE` e `NOTICE`.

- [felipearomani/g733-control](https://github.com/felipearomani/g733-control) (MIT, © Felipe Romani):
  projeto original em Go de que este é um port (protocolo do G733 e estrutura da CLI).
- [HolyJoey/Lghub](https://github.com/HolyJoey/Lghub) (MIT, © HolyJoey): referência para o mouse G703
  (DPI, perfis, LED e aviso de DPI) e para o processamento do Blue VO!CE.
- HeadsetControl, Solaar e libratbag: fontes de referência do protocolo HID++.

Logi Hub é um projeto independente, **não afiliado, patrocinado nem endossado pela Logitech**. Logitech, Logi, G HUB, LIGHTSPEED e Blue VO!CE são marcas de seus respectivos donos.

## Diagnóstico HID++ (Windows)

Para investigar respostas ausentes ou erros do dongle, use as variáveis de ambiente
no PowerShell antes de executar o comando:

```powershell
$env:LOGIHUB_HID_TRACE = "1"
$env:LOGIHUB_HID_TIMEOUT_MS = "5000"
.\logihub.exe raw 8070 8 01 01
```

- `LOGIHUB_HID_TRACE=1` registra no terminal os relatórios HID enviados e recebidos,
  inclusive respostas descartadas, tamanho, tempo decorrido e erros HID++.
- `LOGIHUB_HID_TIMEOUT_MS` define o timeout em milissegundos, aceitando valores de
  800 a 10000. O padrão agora é 2500 ms.
- As variáveis afetam apenas a execução atual do processo; não são gravadas no
  headset nem no Windows.

Para desativar o diagnóstico na sessão atual:

```powershell
Remove-Item Env:LOGIHUB_HID_TRACE -ErrorAction SilentlyContinue
Remove-Item Env:LOGIHUB_HID_TIMEOUT_MS -ErrorAction SilentlyContinue
```

O modo de diagnóstico não altera os parâmetros HID++ enviados nem tenta mudar
as configurações do headset por conta própria.

## Processos em segundo plano

As três funções que iniciam com o Windows rodam, cada uma, a partir de uma cópia do `logihub.exe` com o nome da função, na mesma pasta, e assim aparecem com nomes diferentes no Gerenciador de Tarefas:

| Função | Processo | Comando |
|---|---|---|
| Luzes do headset | `logihub-luzes.exe` | `logihub install` |
| Blue VO!CE | `logihub-bluevoice.exe` | `logihub voice install` |
| Aviso de DPI do mouse | `logihub-dpi.exe` | `logihub mouse install` |

As cópias são criadas e atualizadas automaticamente quando o `logihub.exe` muda. Se a pasta não aceitar gravação, o processo roda como `logihub.exe`.

O ícone fica em `assets/` (SVG, PNG e ICO) e é usado pelo app desktop (`desktop/src-tauri/icons/`) e embutido no `logihub.exe`.

## Modo de um processo só (opcional)

`logihub background` roda as luzes do headset, o aviso de DPI e, se pedir, o Blue VO!CE em **um** processo (`logihub-hub.exe`):

```
logihub background install                      luzes + DPI, inicia com o Windows
logihub background install --voice --monitor G733   inclui o Blue VO!CE e o monitoramento da voz (tudo depois de --voice vai para "voice run")
logihub background stop | uninstall | autostart
```

`install` troca as três entradas separadas por uma só. **O Blue VO!CE só inicia com o Windows se você passar `--voice`** (sem ele o hub roda só luzes e DPI); a DLL é conferida na hora de instalar. O hub anota quando cada função começa e termina em `%APPDATA%\LogiHub\logs\hub.log`. Neste modo, parar uma função pelo `stop` dela encerra o processo inteiro; use `logihub background stop`. O padrão continua sendo um processo por função, que permite ligar e desligar cada uma.

Com o modo background instalado, `install`, `mouse install` e `voice install` recusam (criariam de novo as entradas e as cópias separadas), e o app desktop não encerra o hub pelos botões de cada função: use `logihub background stop`.

## Se o programa mudar de pasta

As entradas de inicialização guardam o caminho completo do programa. `logihub repair` (o app desktop chama ao abrir) refaz as que apontam para um arquivo que não existe mais.

## Blue VO!CE e a DLL da Logitech

O Blue VO!CE usa a DLL `logi_audio_dts_studio_capture_apo.dll`, que **não faz parte deste projeto** e não pode ser redistribuída: ela precisa vir de uma instalação do G HUB (o programa também procura na pasta de configuração `%APPDATA%\LogiHub` e ao lado do `logihub.exe`). O `.gitignore` bloqueia `*.dll` e o workflow de release falha se alguma DLL entrar no pacote.

## Assinatura de código

Executáveis sem assinatura podem acionar o SmartScreen e alguns antivírus. O workflow de release assina `logihub.exe` e `logihub-desktop.exe` automaticamente se o repositório tiver os secrets `WINDOWS_CERT_BASE64` (o `.pfx` em base64) e `WINDOWS_CERT_PASSWORD`; sem eles, a assinatura é pulada.

## Equalizador

O EQ usa o [Equalizer APO](https://sourceforge.net/projects/equalizerapo/). Rode `logihub eq install` (ou use o botão na tela do Equalizador), instale, marque o G733 em **Reprodução** e reinicie o PC. O Logi Hub grava `logihub-eq.txt` na pasta `config` do APO e acrescenta um `Include` no `config.txt` (com cópia em `config.txt.logihub.bak`).

`logihub eq diagnose` continua testando o EQ interno do headset.
