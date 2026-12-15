# Logi Hub

**Controle seus periféricos Logitech G sem depender do Logitech G HUB.**

O Logi Hub é um aplicativo para Windows desenvolvido em Rust, com interface gráfica e suporte aos periféricos Logitech G733 e G703.

Permite controlar configurações do headset e do mouse diretamente pelo software, incluindo:

- **G733:** controle de iluminação RGB, equalizador, sidetone, desligamento automático e informações da bateria.
- **G703:** configuração de DPI, taxa de atualização, iluminação RGB, botões e monitoramento de DPI.
- **Blue VO!CE:** processamento de áudio e configurações de microfone.
- **Equalizador:** personalização do áudio do headset.
- **Inicialização automática:** execução de funções selecionadas junto com o Windows.
- **Atualizações:** verificação e instalação de novas versões diretamente pelo aplicativo.

> **Status do projeto:** em desenvolvimento e testes. Nem todas as funcionalidades foram completamente validadas em dispositivos físicos. Algumas alterações são gravadas diretamente na memória dos periféricos e podem apresentar comportamentos inesperados.

## Dependências externas

Algumas funcionalidades utilizam componentes de áudio externos, pois o processamento é realizado por softwares e drivers instalados no Windows.

| Funcionalidade | Dependência necessária |
|---|---|
| Blue VO!CE | VB-CABLE e DLL de processamento de áudio da Logitech |
| Equalizador | Equalizer APO |

### Blue VO!CE

O processamento de áudio utiliza a biblioteca `logi_audio_dts_studio_capture_apo.dll`, originalmente fornecida pelo Logitech G HUB.

Também é necessário o **VB-CABLE**, que funciona como um dispositivo virtual de áudio e permite o encaminhamento do sinal entre os componentes de processamento.

A DLL não é distribuída junto com o Logi Hub e deve ser obtida separadamente a partir de uma instalação do Logitech G HUB.

- [VB-CABLE](https://vb-audio.com/Cable/)
- [Logitech G HUB](https://www.logitechg.com/pt-br/software/g-hub.html)

### Equalizador

O equalizador utiliza o **Equalizer APO** para aplicar os ajustes de áudio no Windows.

Após instalar o Equalizer APO, utilize a opção de instalação do equalizador no Logi Hub, selecione o G733 como dispositivo de reprodução e reinicie o computador.

- [Equalizer APO](https://sourceforge.net/projects/equalizerapo/)

## Instalação e atualizações

Baixe a versão mais recente na seção **Releases** do GitHub.

O aplicativo verifica automaticamente a disponibilidade de atualizações e permite instalá-las mediante confirmação.

Os executáveis publicados atualmente não possuem assinatura de código, portanto o Windows SmartScreen pode apresentar um aviso durante a primeira execução.

## Créditos e licenças

O Logi Hub utiliza como referência e base de desenvolvimento os seguintes projetos:

- [felipearomani/g733-control](https://github.com/felipearomani/g733-control) — MIT, © Felipe Romani. Projeto original utilizado como base para o protocolo do G733 e estrutura de comunicação.
- [HolyJoey/Lghub](https://github.com/HolyJoey/Lghub) — MIT, © HolyJoey. Referência para o suporte ao G703 e processamento Blue VO!CE.
- [HeadsetControl](https://github.com/Sapd/HeadsetControl), [Solaar](https://github.com/pwr-Solaar/Solaar) e [libratbag](https://github.com/libratbag/libratbag) — referências técnicas para o protocolo HID++.

O projeto é distribuído sob a licença MIT. Consulte os arquivos `LICENSE` e `NOTICE` para informações completas sobre licenças e direitos autorais de terceiros.

---

**Aviso:** Logi Hub é um projeto independente, não afiliado, patrocinado ou endossado pela Logitech. Logitech, Logi, G HUB, LIGHTSPEED e Blue VO!CE são marcas de seus respectivos proprietários.
