# 0004. `swaptop report`: JSON Lines somente leitura para agentes e scripts

## Status

Aceito

## Contexto

Agentes como Claude Code, Codex e Gemini CLI rodam comandos num shell sem TTY, leem o stdout e esperam o comando terminar dentro de um timeout (o Bash do Claude Code tem 2 minutos por padrão). A TUI não serve para eles: precisa de terminal, não termina sozinha e desenha em vez de entregar dados. O agente quer os mesmos números que a TUI mostra (veredito, PSI, taxas de swap, dispositivos, processos, ajustes do kernel), numa forma que consiga ler e numa janela de tempo que ele escolhe.

## Decisão

- Um subcomando explícito, `swaptop report [--interval N] [--duration N] [--top N]`. Nada de detectar o modo pelo TTY: `swaptop` sem TTY falha com exit 2 e aponta para `swaptop report`.
- **Somente leitura.** O `report` não tem opção que mude swap, processos, fstab ou ajustes, nem quando roda como root. As ações ficam na TUI, que pede confirmação a uma pessoa.
- **Sempre termina.** Sem `--duration` sai uma amostra; com ele saem `duration / interval` amostras. Um modo contínuo ficou de fora da primeira versão.
- **Mesmo pipeline da TUI.** O `report` usa o mesmo `PlatformBridge` e o mesmo reducer, coletando uma vez por segundo independente do `--interval`. Veredito, médias de 10s e Swap Δ saem idênticos aos da TUI, e o summary vê os picos entre duas amostras. Para ler processos em toda coleta, a sessão fica na aba Processes; os ajustes chegam pelo `LoadTuning` que a entrada na aba Tuning devolve. As decisões (quando emitir, o que cada linha tem, o summary) ficam em `src/report/`, testáveis; o `main` só faz o `select!`, encaminha os comandos e escreve as linhas.
- **Formato:** JSON Lines no stdout, uma linha por objeto, com flush a cada linha. Cada linha tem `type`: `meta` primeiro, `sample` por intervalo, `error` quando uma coleta ou a leitura do tuning falha (a execução segue, e coleta que falhou não gera amostra) e `summary` no fim, também quando um sinal interrompe (`interrupted: true`). Stdout fechado encerra com exit 0.
- **Contrato estável:** a unidade fica no nome do campo (`_bytes`, `_pages`, `_percent`, `_per_sec`, `_seconds`, `_minutes`), o valor que o sistema não dá é `null` e o campo nunca some. `schema_version` sobe quando um campo muda de significado ou sai; campo novo não muda a versão.
- **Aquecimento de 5s** antes da primeira amostra, e por isso `--duration` vai de 5 a 3600. As taxas precisam de duas coletas e o veredito fica em `measuring` enquanto as coletas não cobrem um segundo inteiro (com 1s de aquecimento, a amostra única saía sempre `measuring`). Cinco segundos dão também alguns pontos à média de 10s e ao Swap Δ por processo, em vez de um só.
- **Documentação no próprio binário:** o `swaptop --help` traz a seção para agentes, com os campos, as unidades e os limiares do veredito impressos a partir das constantes de `verdict.rs`.
- **Parser de CLI escrito à mão, sem dependência:** são cerca de 90 linhas para o subcomando e as três opções. Medido num crate mínimo com a mesma interface, o `clap` derive soma 476 KB ao binário stripped (341 KB contra 817 KB), 19 crates e uns 3s de build release; o `lexopt` soma 16 KB e 1 crate, mas só substitui a leitura de `--opcao valor` e `--opcao=valor`, ficando as faixas, os padrões e as mensagens com o swaptop. O help é escrito à mão em qualquer caso, porque interpola as constantes do veredito. Vale rever se surgir um terceiro subcomando.

## Consequências

- Qualquer agente com shell usa o swaptop sem configurar nada: `swaptop --help` explica e `swaptop report` entrega.
- Uma amostra única leva cerca de 5s, e uma janela leva 5s mais `(amostras - 1) × --interval`: `--interval 5 --duration 60` termina em cerca de 60s.
- Entram `serde` e `serde_json` como dependências.
- Mudar um campo do JSON quebra os testes de `src/report/tests.rs`, que comparam o JSON inteiro de um estado fixo. Uma mudança de significado precisa subir o `SCHEMA_VERSION` e atualizar o help e o `docs/report.md`.
- Um servidor MCP pode vir depois, por cima da mesma `ReportSession`.
