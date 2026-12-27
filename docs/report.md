# swaptop report: dados para agentes e scripts

O `swaptop report` coleta os mesmos dados da TUI sem precisar de terminal e escreve tudo em JSON Lines no stdout. Foi feito para agentes como Claude Code, Codex e Gemini CLI, que rodam comandos num shell e leem a saída, mas serve para qualquer script. É somente leitura, não precisa de root e sempre termina sozinho. A referência que o agente lê fica no `swaptop --help`, e as decisões por trás estão no [ADR 0004](adr/0004-report-em-json-lines-para-agentes.md).

## Uso

```bash
swaptop report                                  # uma amostra, depois de ~5s
swaptop report --interval 5 --duration 60       # 12 amostras ao longo de um minuto
swaptop report --duration 30 --top 3 | tail -1  # só o summary
swaptop report | jq 'select(.type=="sample") | .verdict'
```

![swaptop report filtrado com jq](screenshots/report.png)

| Opção | Faixa | Padrão | O que faz |
|-------|-------|--------|-----------|
| `--interval` | 1 a 60 | 1 | Segundos entre amostras |
| `--duration` | 5 a 3600, e pelo menos `--interval` | nenhum (uma amostra) | Segundos de amostragem: gera `duration / interval` amostras. A execução dura mais, veja Tempo |
| `--top` | 0 a 100 | 10 | Processos por amostra, do maior swap para o menor |

As opções aceitam `--opcao valor` e `--opcao=valor`. Valor fora da faixa sai com exit 2 e a mensagem no stderr.

## Tempo

A coleta acontece a cada segundo, qualquer que seja o `--interval`. Assim as taxas, a média de 10s e os picos do summary veem todos os segundos, como na TUI. A primeira amostra sai cerca de 5s depois do início, quando as coletas já cobrem tempo suficiente para as taxas, o veredito e o Swap Δ por processo. Por isso o `--duration` mínimo é 5. Depois sai uma a cada `--interval`, num total de `duration / interval` amostras, arredondado para baixo e no mínimo uma. A execução leva cerca de 5s mais `(amostras - 1) × --interval`, então `--interval 5 --duration 60` termina em cerca de 60s. Uma coleta que falha não gera amostra e o slot dela é pulado, sem amostras seguidas para compensar; a execução continua até imprimir todas as amostras previstas, então falhas a deixam mais longa.

## Linhas

Cada linha é um objeto JSON com o campo `type`, nesta ordem:

| `type` | Quando | Conteúdo |
|--------|--------|----------|
| `meta` | primeira linha; em execução normal, depois da primeira coleta e da leitura do tuning (um erro ou sinal pode antecipá-la) | `schema_version`, versão do swaptop, `started_at` (RFC 3339, UTC), `kernel_release`, `is_root`, as opções, `tuning` (lido uma vez) e `swap_setup` |
| `sample` | uma por intervalo | `index`, `elapsed_seconds`, `memory`, `verdict`, `pressure`, `swap_activity`, `biggest_swap_out`, `devices`, `zswap`, `processes` |
| `error` | falha recuperável de uma coleta ou da leitura do tuning | `elapsed_seconds`, `message`; a execução segue, e uma coleta que falhou não gera amostra |
| `summary` | última linha | `samples`, `collections`, `interrupted`, mínimo, máximo e média de RAM e swap, `worst_verdict`, `max_pressure`, taxas máximas e `top_swap_growth`, `zswap` e `advice` |

`sample.zswap` traz os ajustes, o uso do pool sobre o limite (`pool_used_percent`), a economia, as taxas do pool em `activity` (`store_pages_per_sec`, `load_pages_per_sec` e `writeback_pages_per_sec`, em páginas por segundo; `swap_activity` conta só a E/S dos dispositivos de swap) e, com root, os contadores do debugfs em `debugfs`. `summary.zswap` traz o pico do pool, o pico do uso sobre o limite e as páginas escritas de volta na janela.

Os campos de cada linha, com unidade e significado, estão no `swaptop --help`. As regras do contrato:

- a unidade está no nome do campo: `_bytes`, `_pages` (e `pages_read_back`), `_percent` (0 a 100), `_per_sec`, `_seconds`, `_minutes`;
- valor que o sistema não dá sai `null`, e o campo nunca some: um usuário sem nome para o uid, um relógio fora de 1970 a 9999 no `started_at`;
- a `average_10s` cobre o intervalo mais recente de pelo menos 10s (mais longo depois de uma falha nas coletas), ou só os segundos vistos até ali quando a execução é mais nova;
- campo novo pode aparecer sem mudar o `schema_version`; campo que muda de significado ou sai sobe a versão.

O `worst_verdict` do summary é o pior nível visto na execução e guarda quando ele apareceu pela primeira vez. Um `measuring` só fica ali se nada além dele apareceu.

## Arranjo do swap e conselhos

O `meta.swap_setup` diz como o swap ativo está montado: `no_swap`, `disk_only`, `zswap_disk`, `zram_only`, `zram_disk` ou `zram_zswap`. Sai `null` quando nenhuma coleta terminou antes da linha (um erro ou um sinal força o `meta`).

O `summary.advice` lista toda regra que se aplicou em alguma coleta da execução, na ordem das regras e com o texto mais recente, cada uma com `id`, `setup`, `evidence`, `prescription`, `cost` e `source`. Sem nenhuma, sai `[]`. Os `id`s e os limiares estão no `swaptop --help`, e as regras em [tuning.md](tuning.md#conselhos-sobre-o-arranjo-do-swap). O `report` não aplica nada. Um item, de uma máquina com swap só em zram:

```json
{"id":"page_cluster_with_zram","setup":"zram_only","evidence":"vm.page-cluster is 3 with zram active","prescription":"vm.page-cluster = 0 (Tuning tab: Enter applies, s saves)","cost":"Swap on disk benefits from readahead, which this turns off too.","source":"kernel admin-guide/sysctl/vm.rst, Pop!_OS zram default (pop-default-settings)"}
```

## Exemplo real

Uma amostra (`swaptop report --top 2`) numa máquina com zram cheio na frente de uma partição. A captura é anterior aos campos `swap_setup` e `advice`. O `tuning` do meta foi cortado para os dois primeiros itens, e o usuário e o UUID do disco foram trocados por valores fictícios:

A saída abaixo foi capturada antes dos campos de zswap da #33, então o objeto `zswap` do `sample` está abreviado e o `summary.zswap` não aparece.

```json
{"type":"meta","schema_version":1,"swaptop_version":"1.0.0","started_at":"2026-12-21T00:38:57Z","kernel_release":"7.0.0-48-generic","is_root":false,"interval_seconds":1,"duration_seconds":null,"samples_planned":1,"top":2,"tuning":[{"name":"vm.swappiness","current":"15","default":"60","persisted_value":"15","persisted_in":"/etc/sysctl.d/99-swappiness.conf","read_only":false,"range":{"min":0,"max":200}},{"name":"vm.vfs_cache_pressure","current":"100","default":"100","persisted_value":null,"persisted_in":null,"read_only":false,"range":{"min":0,"max":10000}}]}
{"type":"sample","index":0,"elapsed_seconds":5.057,"memory":{"ram":{"total_bytes":32534040576,"used_bytes":17985232896,"used_percent":55.28},"ram_available_bytes":14548807680,"swap":{"total_bytes":40802181120,"used_bytes":21061730304,"used_percent":51.62}},"verdict":{"level":"ok","kind":"idle_swap","minutes_until_swap_full":null},"pressure":{"some_avg10_percent":0.0,"some_avg60_percent":0.0,"some_avg300_percent":0.0,"full_avg10_percent":0.0,"full_avg60_percent":0.0,"full_avg300_percent":0.0},"swap_activity":{"page_size_bytes":4096,"last_interval":{"swap_in_pages_per_sec":1.99,"swap_out_pages_per_sec":0.0,"swap_in_bytes_per_sec":8148.12,"swap_out_bytes_per_sec":0.0,"major_faults_per_sec":0.99},"average_10s":{"swap_in_pages_per_sec":5.0,"swap_out_pages_per_sec":0.0,"swap_in_bytes_per_sec":20465.61,"swap_out_bytes_per_sec":0.0,"major_faults_per_sec":3.8},"pages_read_back":25,"read_back_window_seconds":5},"biggest_swap_out":null,"devices":[{"path":"/dev/zram0","kind":"zram","active":true,"priority":100,"total_bytes":6442446848,"used_bytes":6441861120,"used_percent":99.99,"boot":{"status":"configured","origin":"zram_generator","detail":null},"compressed":{"algorithm":"zstd","original_bytes":6071742464,"ram_used_bytes":1597517824,"disksize_bytes":6442450944,"incompressible_bytes":111669248,"ratio":3.8}},{"path":"/dev/nvme0n1p1","kind":"partition","active":true,"priority":-1,"total_bytes":34359734272,"used_bytes":14619869184,"used_percent":42.55,"boot":{"status":"configured","origin":"fstab","detail":"/dev/disk/by-uuid/0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0 none swap sw 0 0"},"compressed":null}],"zswap":{"enabled":false,"compressor":"lzo","max_pool_percent":20,"pool_bytes":0,"stored_bytes":0},"processes":[{"pid":11192,"name":"gnome-shell","user":"alice","swap_bytes":412688384,"rss_bytes":381779968,"swap_growth_bytes_per_sec":0.0,"cpu_percent":14.0,"oom_score":740,"exe_path":"/usr/bin/gnome-shell"},{"pid":11519,"name":"insync","user":"alice","swap_bytes":378187776,"rss_bytes":95313920,"swap_growth_bytes_per_sec":0.0,"cpu_percent":1.0,"oom_score":804,"exe_path":"/usr/lib/insync/insync"}]}
{"type":"summary","samples":1,"collections":6,"elapsed_seconds":5.057,"interrupted":false,"ram":{"total_bytes":32534040576,"min_used_bytes":17954775040,"max_used_bytes":17989697536,"avg_used_bytes":17977720832,"max_used_percent":55.29},"swap":{"total_bytes":40802181120,"min_used_bytes":21061730304,"max_used_bytes":21061812224,"avg_used_bytes":21061776725,"max_used_percent":51.62},"worst_verdict":{"level":"ok","kind":"idle_swap","minutes_until_swap_full":null,"elapsed_seconds":1.054},"max_pressure":{"some_avg10_percent":0.0,"full_avg10_percent":0.0},"max_swap_in_pages_per_sec":14.08,"max_swap_out_pages_per_sec":0.0,"top_swap_growth":[]}
```

## Código de saída

| Código | Quando |
|--------|--------|
| 0 | a execução terminou, foi interrompida por SIGINT, SIGTERM ou SIGHUP (o summary sai com `interrupted: true`) ou o stdout fechou (`| head -1`) |
| 1 | a coleta não tem como seguir (o bridge morreu, por exemplo) |
| 2 | opção inválida, ou `swaptop` sem subcomando e sem terminal |

## Onde mora o código

- `src/cli.rs`: o parser do subcomando e das opções. O help fica em `src/cli/help.rs`.
- `src/report/mod.rs`: `ReportOptions` e `ReportSession`, que decide quando emitir e o que cada linha tem, além de `write_lines`.
- `src/report/lines.rs`: os structs serde e a conversão de `&AppState` para eles.
- `src/report/summary.rs`: a agregação do summary, feita a cada coleta.
- `src/main.rs`: `run_report` monta o bridge e a sessão; `report_loop` faz o `select!` entre o sinal, o bridge e o tick de 1s, encaminha ao bridge os comandos que a sessão devolve, escreve as linhas com `write_lines` e, no fim, o summary. Nenhuma decisão sobre o conteúdo mora ali.
