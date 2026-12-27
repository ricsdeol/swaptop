# Ajuda (`?`) e explicação (`i`)

Dois atalhos funcionam nas quatro abas. `?` abre a ajuda da aba atual: os atalhos reais e um glossário curto. `i` abre uma explicação do elemento em foco, número por número, para quem não conhece o kernel.

![Ajuda do Overview](screenshots/help.png)

## Ajuda (`?`)

A ajuda lista os atalhos do contexto atual, depois o glossário da aba, e fecha com a seção "AI agents and scripts", igual em todas as abas, que aponta o `swaptop report` e o `swaptop --help` para quem quer pedir o diagnóstico a um agente (ver [report.md](report.md)). Rola com `j`/`k` (ou as setas) e `PgUp`/`PgDn`, e fecha com `Esc`, `?` ou `q`. Na aba Processes ela inclui também as teclas do filtro e do detalhe do processo, na aba Devices as da confirmação e do assistente de swap file, na aba Tuning as da edição de um valor.

O texto é quebrado em 72 colunas já na montagem, não na hora de desenhar. É assim que o reducer sabe quantas linhas existem e limita a rolagem à última linha sem precisar do tamanho do terminal. Abaixo de 76 colunas as linhas são cortadas à direita.

![Fim da ajuda, com a seção para agentes](screenshots/help-agents.png)

### A tabela de atalhos é a fonte única

Os atalhos moram em `KEY_BINDINGS`, em `src/help/mod.rs`, uma entrada por linha:

```rust
Binding::listed(Scope::Processes, &[plain('g')], "g", "group by app, user or cgroup"),
```

Cada entrada tem o escopo (`Scope`), as teclas de verdade (`KeyEvent`, usadas pelos testes), o rótulo que a ajuda mostra e a descrição. Escopo é onde a tecla vale: `Global` (junto com a aba), uma aba, ou um overlay.

O teste `src/help/probe_tests.rs` aperta toda tecla imprimível, as de edição, as setas, `PgUp`/`PgDn`, `F1` a `F12` e `Ctrl+C` em cada escopo e compara com a tabela, nos dois sentidos:

- uma tecla que o `resolve_key` aceita e que não tem entrada falha com `Scope: tecla resolves to Action but KEY_BINDINGS has no entry for it`;
- uma entrada cuja tecla o `resolve_key` ignora falha, para a ajuda não mentir.

Campos de texto (o filtro, os campos do assistente) têm uma entrada `Binding::typing`, porque aceitam qualquer caractere. Quem acrescentar uma aba nova precisa de uma variante em `Scope`, de um braço em `probes` do teste, das entradas e de um braço em `sections` e em `glossary::entries`. O `match` é exaustivo, então o compilador cobra.

O rodapé também é checado contra a tabela: cada tecla que ele mostra precisa estar no rótulo de uma entrada do escopo.

## Rodapés

Quatro ou cinco atalhos, sempre terminando em `? help`. As demais teclas estão na ajuda.

| Aba | Rodapé |
|-----|--------|
| Overview | `j/k panel`, `i explain`, `q quit`, `? help` |
| Processes | `j/k navigate`, `Enter details`, `i explain`, `q quit`, `? help` |
| Devices | `j/k navigate`, `a/d on/off`, `i explain`, `q quit`, `? help` |
| Tuning | `j/k navigate`, `Enter change`, `s save on boot`, `q quit`, `? help` |

Dentro de um overlay o rodapé muda: no filtro e na edição de um valor só aparecem as teclas daquele modo (ali `q` e `?` são texto), na ajuda e na explicação `j/k scroll` e `Esc close`, e nos modais com a própria legenda não aparece nada além do status.

## Explicação (`i`)

![Explicação do veredito](screenshots/explain-verdict.png)

O popover começa por um resumo curto e pelo veredito (`✓`, `▲` ou `▲` vermelho), e o detalhe vem logo abaixo, nesta ordem:

1. **What it is**: o que é, em linguagem de quem não conhece o kernel.
2. **How the numbers fit together**: a conta que liga os números (`3.8x = 5.6 GiB ÷ 1.5 GiB`, `saving = 5.6 GiB − 1.5 GiB`).
3. **Is it a problem now?**: o julgamento com os valores do momento.
4. **Terms that confuse**: os termos que enganam (`Used` não é custo em RAM, `disksize` limita o tamanho sem comprimir, zswap é outro mecanismo).
5. **What you can do**: o que dá para fazer. Nos conselhos sobre o arranjo, um valor ou comando só aparece quando uma [regra](tuning.md#conselhos-sobre-o-arranjo-do-swap) o sugere, com evidência, custo e fonte.
6. **Where the numbers come from**: o arquivo e o campo de cada número.

Seções sem conteúdo para aquele elemento são omitidas. O popover cresce até a altura do texto e para a duas linhas das bordas do terminal. Quando o texto é maior, rola com `j`/`k`, `PgUp`/`PgDn`, e `Esc`, `i` ou `q` fecham.

### O que o `i` explica

| Onde | Alvo |
|------|------|
| Overview | O painel em foco, marcado com `▸`: RAM, Swap, Verdict, Pressure (PSI) ou Swap activity. `j`/`k` mudam o foco. Na linha compacta o marcador fica no segmento (`PSI` ou `swap in`, que com o zswap ligado vira `disk in`), e no layout mínimo, que esconde esses dois, o foco pula Pressure e Activity. |
| Processes | O processo selecionado. Numa linha de grupo o `i` avisa para abrir o grupo com `→`. |
| Devices | O device selecionado: zram, partição, swap file, ativo ou não. Explica também a coluna Boot (`fstab ✓`, `zram-gen`, `systemd`, `✗ lost`, `?`). |
| Tuning | O ajuste selecionado ou, com o foco no bloco Swap setup (`k` na primeira linha), o arranjo do swap: devices e números, a evidência, o texto exato e o custo de cada conselho, e as fontes. |

O alvo é guardado como identidade (`ExplainTarget`: pid, caminho do device, painel, ajuste), nunca como cópia dos valores. O popover lê o estado a cada quadro, então os números andam enquanto ele está aberto, e um processo que terminou ou um device que sumiu aparece como "no longer in the process table".

### Bloco Swap setup

Depois da primeira coleta, a aba Tuning mostra acima da tabela o bloco `Swap setup: <arranjo>`, com um conselho por linha ou `No change suggested.`. Quando o terminal não tem linhas para ele, o arranjo e a contagem de sugestões vão para o título da tabela (`Kernel memory settings · swap: zram only, 2 suggestions`), e `k` e `i` continuam funcionando. Os detalhes estão em [tuning.md](tuning.md#bloco-swap-setup).

![Explicação de um processo](screenshots/explain-process.png)

![Explicação de um ajuste da aba Tuning](screenshots/explain-tuning.png)

### Quando um valor é preocupante

As regras estão em `src/app/explain/` e são funções puras sobre os valores do momento. Os limiares nunca são copiados: vêm de `src/app/verdict.rs`.

| Elemento | Regra |
|----------|-------|
| Pressure (PSI) | `psi_level(some, full)`, a mesma função que o veredito usa: `high` com `some` ≥ 20% ou `full` ≥ 5%, `watch` com `some` ≥ 5%. |
| Swap activity | `watch` quando a média de swap-in em 10 s chega a `SWAP_IN_WATCH_PAGES_PER_SEC` (10 pg/s). `high` quando o veredito é `Exhausting`. |
| Verdict | O nível e o tipo do próprio veredito, com o que fazer em cada caso. |
| RAM e Swap used | Seguem o nível do veredito. A porcentagem sozinha nunca é julgada: 48% de swap pode estar tudo bem. |
| Processo | Preocupante só quando o swap dele cresce (`Swap Δ` ≥ 1 B/s) enquanto o veredito não é `ok`. Crescer com a máquina calma é estacionar páginas, não problema. O OOM score (que depende da memória do processo e do `oom_score_adj`, e pode passar de 1000) não é julgado, só explicado, e se diz que é o maior da lista quando for (um corte fixo seria chute). |
| Device | `Watch` quando está cheio (95% ou mais, `FULL_PERCENT` de `overflow.rs`) e o kernel já usa o próximo, ou quando recebe o transbordo de um device mais rápido. `High` quando está cheio e não há outro swap com espaço (cheio com outro device ainda com espaço é só informação). Um swap ativo que nada lista para o boot (`✗ lost`) sobe para `Watch`. |
| Swap setup | `Watch` quando alguma regra se aplica, senão `ok`. |
| Ajuste do Tuning | É `watch` quando uma regra sugere outro valor (a avaliação diz o valor, a evidência e a fonte) ou quando o valor salvo para o boot (`sysctl.d`) é diferente do valor vivo: no próximo boot ele muda. Defaults que o kernel calcula (`auto`, `config`) não são comparados. |

### Fontes dos números

Cada explicação diz de onde vem cada número. As fontes citadas são as que o código lê de fato:

| Dado | Fonte |
|------|-------|
| RAM total e disponível | `MemTotal` e `MemAvailable` de `/proc/meminfo`, lidos pelo `sysinfo` |
| Swap total e usado | `SwapTotal` e `SwapFree` de `/proc/meminfo`; os devices vêm de `/proc/swaps` |
| PSI | `/proc/pressure/memory` |
| Swap in, swap out, major faults | `pswpin`, `pswpout` e `pgmajfault` de `/proc/vmstat` |
| zram | `/sys/block/zramN/mm_stat` (campo 1 `orig_data_size`, campo 3 `mem_used_total`, campo 8 `huge_pages`), `disksize` e `comp_algorithm` |
| zswap | `/sys/module/zswap/parameters/*`, `Zswap`/`Zswapped` de `/proc/meminfo`, `zswpin`/`zswpout`/`zswpwb` de `/proc/vmstat` e, com root, os contadores de `/sys/kernel/debug/zswap/` |
| Processo | `VmSwap` e `VmRSS` de `/proc/<pid>/status`, `/proc/<pid>/oom_score`; o `Swap Δ` é calculado pelo swaptop |
| Ajuste do Tuning | `/proc/sys/...` ou `/sys/module/zswap/parameters/...`; o valor salvo vem de `sysctl.d` ou de `/proc/cmdline` |

## Limitações

- Abaixo de 76 colunas (ajuda) ou 68 (explicação) as linhas são cortadas à direita, porque o texto é quebrado numa largura fixa para a rolagem ser exata (uma palavra mais comprida que a linha, como um caminho, é partida na largura do texto: 64 colunas na explicação, 72 na ajuda). Em 40x8 dá para rolar até o fim, mas cada linha aparece pela metade.
- Os textos estão só em inglês, como o resto da interface.
- A explicação do zram usa `zram-generator` como exemplo do jeito de aumentar o zram. Quem configura o zram de outra forma precisa trocar o arquivo, e o texto não detecta isso.
