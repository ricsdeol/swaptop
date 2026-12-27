# 0005. Prescrever ajustes de swap com fonte, evidência e custo, sem aplicar sozinho

## Status

Aceito

## Contexto

O swaptop explicava os números e os ajustes, mas nunca dizia o que fazer: as explicações citavam valores comuns e paravam ali. Quem vê um zram cheio na frente de um disco, ou `vm.swappiness` em 15 com swap só em zram, precisa saber o que mudar, e a resposta depende do arranjo do swap (disco, zram, zswap) que o swaptop já coleta.

## Decisão

- O swaptop passa a **prescrever**: uma tabela de regras puras (`src/app/advice.rs`) classifica o arranjo do swap ativo e devolve, para cada regra que se aplica, a **evidência** (os números da máquina), a **prescrição** (a linha ou o comando exato), o **custo** e a **fonte**.
- **Nunca aplica sozinho.** Um valor de sysctl sugerido só preenche o editor da aba Tuning, que continua exigindo root e a confirmação de uma pessoa. Cmdline do kernel, `zram-generator.conf` e swap file são instruções para a pessoa seguir. O `swaptop report` só lista os conselhos.
- **Sem regra, sem conselho.** A tela e as explicações não dizem mais do que as regras dizem, e uma regra sem dado suficiente (tuning não lido, kernel sem zswap) fica calada.
- **Limiares num lugar só.** Cada limiar e valor é uma `pub const` em `advice.rs` (os do veredito continuam em `verdict.rs` e o de device cheio em `overflow.rs`), e o `swaptop --help` imprime a partir delas.
- **Nunca sugere tirar o swap em disco.** Com `resume=` na linha de comando, os conselhos que mexem no arranjo dizem que o disco precisa caber a RAM. O `resume=` só é conhecido depois que o tuning é lido: na TUI, antes de a aba Tuning carregar, ele ainda não entra na conta (o `report` lê o tuning antes da primeira coleta).

## Consequências

- As regras são uma posição do projeto: mudar um valor exige atualizar a fonte, os testes de texto fixo, o help e o `docs/tuning.md`.
- O `report` ganha `meta.swap_setup` e `summary.advice`, campos novos que não mudam o `SCHEMA_VERSION`.
- O teto do pool do zswap fica de fora desta versão.
