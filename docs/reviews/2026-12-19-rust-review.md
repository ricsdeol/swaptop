# Revisão do swaptop pelas skills de Rust (2026-12-19)

Análise de `src/` inteiro (commit `12a4778`) feita por cinco revisores em paralelo, cada um aplicando uma skill de `.agents/skills/`: `rust-engineer`, `rust-best-practices`, `rust-async-patterns`, `rust-patterns` e `rust-testing`. Achados repetidos entre revisores foram fundidos, e a coluna **Skills** mostra quem apontou cada um. Os marcados com ✔ foram conferidos à mão no código ou no `/proc` desta máquina; os demais vêm da leitura dos revisores.

Legenda das skills: **E** engineer, **B** best-practices, **A** async-patterns, **P** patterns, **T** testing.

**Andamento das correções:** ✅ na coluna `#` marca item corrigido, testado e revisado. Performance (#27 a #30) foi feita depois, medida com o app ocioso por 20s em 160x50: Overview 33 → 7 ticks, Processes 145 → 42, Devices 23 → 7.

## Prioridade 1: bugs e segurança

| # | Achado | Onde | Skills | ✔ |
|---|--------|------|--------|---|
| ✅ 1 | **Panic com caractere acentuado no campo Path.** `cursor_visual_col` fatia `value[..cursor]` em bytes, mas `tui_input::Input::cursor()` devolve codepoints. Digitar `é` e mover o cursor derruba a TUI. Correção: usar `input.visual_cursor()`. | `src/ui/create_swap.rs:153,371` | T | ✔ |
| ✅ 2 | **Confirmação age sobre o dispositivo errado.** `confirm_action` guarda só o `DeviceOpKind`; o path é lido de `devices[selected_dev]` no Enter. A lista é refeita a cada 1s (e `read_dir("/dev")` não tem ordem garantida), então `swapoff`, reset ou activate podem cair noutro dispositivo, como root. `ConfirmOffDelete` já captura o path. Correção: `confirm_action: Option<PendingDeviceOp { path, kind }>` preenchido em `handle_request_confirm`. | `src/input.rs:216-224`, `src/app/devices.rs:28`, `src/ui/devices.rs:238` | E, B, P | ✔ |
| ✅ 3 | **Criação do swapfile segue symlink e nasce legível.** `check_target_file` usa `fs::metadata` (segue link), `fallocate`/`dd of=` como root seguem o link, e o arquivo só vira 0600 no passo 4. Um fd aberto nessa janela lê páginas de memória depois do `swapon`. `fallocate`, `dd` e `mkswap` são resolvidos pelo `PATH`. Correção: `OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(O_NOFOLLOW)`, alocar pelo fd (`posix_fallocate` ou zeros), `symlink_metadata` na verificação, caminho absoluto ou `env_clear()` nos comandos externos. | `src/platform/linux/create_swap.rs:112-189,223` | E, B | ✔ |
| ✅ 4 | **Overflow no tamanho do swap.** `size_value * multiplier()` sem `checked_mul`: panic em debug com o mutex do estado travado, wrap em release (2^34 GB vira 0 bytes). `needed + needed / 10` em `check_disk_space` também. Os `.expect("validated by reducer")` reparseiam texto, e com `activate_only` o reducer nem valida. Correção: reducer produz um `CreateSwapRequest` validado com `checked_mul`; `main` só repassa. | `src/main.rs:162-170`, `src/app/create_swap.rs:69,84-98`, `src/platform/linux/create_swap.rs:254` | E, B, A, P | ✔ |
| ✅ 5 | **Filtro de kernel threads nunca casa.** `is_kernel_thread` exige `[...]`, mas `Name:` em `/proc/<pid>/status` vem sem colchetes (`kthreadd`, `pool_workqueue_release`). Kernel threads aparecem na tabela e podem receber SIGTERM pelo detalhe. O teste passa porque usa nome forjado. Correção: `PPid == 2` (ou o próprio pid 2), e teste com `status` real. | `src/platform/linux/proc_reader.rs:67,136,293` | E, B | ✔ |
| ✅ 6 | **Arquivo parcial após falha bloqueia nova tentativa.** Falha nos passos 3 a 5 (ENOSPC, chmod, mkswap) deixa o arquivo, e a próxima tentativa é recusada com "file exists and is not a swap file". O `dd` também fica órfão se o app sair no meio. Correção: guard RAII que remove o arquivo criado nesta execução; `spawn()` com `Child` e flag de cancelamento. | `src/platform/linux/create_swap.rs:158-198,266` | E, A | ✔ |
| ✅ 7 | **`remove_file` como root sem validar o alvo.** `DeleteOnly`/`OffAndDelete` apagam qualquer path recebido; só a UI garante `SwapKind::File`. Somado ao #2, é perda de dados. Correção: `symlink_metadata(&path)?.is_file()` antes de apagar e recusar fora de arquivo regular. | `src/platform_bridge.rs:139-146` | B | |
| ✅ 8 | **`CString::new(path.to_string_lossy())`** troca bytes não UTF-8 por U+FFFD e opera noutro path; repetido 3 vezes. Correção: helper `c_path(&Path)` com `OsStrExt::as_bytes`, e um único `swapon(path, Option<SwapPriority>)`. | `src/platform/linux/mod.rs:84,99`, `src/platform/linux/create_swap.rs:277` | E, B, P | |

## Prioridade 2: robustez e concorrência

| # | Achado | Onde | Skills | ✔ |
|---|--------|------|--------|---|
| ✅ 9 | **Fila de `Collect` cresce sem limite.** O tick envia `Collect` a cada 1s sem olhar `collect_in_progress`; a bridge é serial e o canal é ilimitado. Um `swapoff` de minutos acumula centenas de coletas, executadas em rajada depois. Correção: só enviar se `!collect_in_progress` (o reducer já mantém essa flag) ou `sync_channel(1)` + `try_send`. Junto: `MissedTickBehavior::Skip` nos dois `interval`. | `src/main.rs:92-110`, `src/platform_bridge.rs:39` | E, B, A | ✔ |
| ✅ 10 | **Varredura pesada de dispositivos a cada segundo.** Todo `Collect` faz `read_dir("/dev")`, lê 4 KiB de cada block device e abre todo `swap*` em `/`, `/var`, `/mnt`. Acorda HDD, pode travar em mídia removível. Correção: `/proc/swaps` no tick; descoberta de inativos sob demanda ou a cada 10 a 30s, com cache. | `src/platform/linux/mod.rs:49-77`, `src/platform/swap_discovery.rs:46-75` | E, B | |
| ✅ 11 | **Panic na thread da bridge fica silencioso.** O panic hook global restaura o terminal, mas o `main` segue desenhando; `send` ignora o erro e `collect_in_progress` fica preso. Correção: `send` devolver `Result` e cancelar o shutdown em erro, ou checar `JoinHandle::is_finished()` no tick. | `src/platform_bridge.rs:96-98`, `src/tui.rs:13-17` | A | |
| ✅ 12 | **SIGTERM/SIGHUP não tratados.** Em raw mode o Ctrl+C chega como tecla; fechar o terminal ou `kill` deixa o terminal em raw mode. Correção: `tokio::signal::unix::signal(terminate/hangup)` no mesmo `select!` e guard RAII com `Drop` chamando `restore_raw()`. | `src/main.rs:56-64` | A | |
| ✅ 13 | **`swap_on`/`swap_reset` perdem a prioridade** (sempre flags 0). Correção: religar com a prioridade lida do `SwapDevice`. Junto: corrigir o comentário "runs inside spawn_blocking", que é falso (é `std::thread`). | `src/platform/linux/mod.rs:87,113-119` | E, A, P | |
| ✅ 14 | **`input.rs` faz I/O** (`compute_path_completions` com `read_dir` dentro de `resolve_key`), contra a regra de camada do CLAUDE.md, no executor tokio. Correção: `Action::RequestPathCompletions` resolvida em `spawn_blocking` ou na bridge. | `src/input.rs:302-309,382-420` | E, B, A, P | |
| ✅ 15 | **`EventStream` com erro ou `None` desliga a entrada em silêncio**; `.fuse()` é supérfluo; cada `CreateSwap` gera duas threads sem dono. | `src/main.rs:117`, `src/platform_bridge.rs:58-71`, `src/platform/linux/mod.rs:144` | A, E | |

## Prioridade 3: design e manutenibilidade

| # | Achado | Onde | Skills |
|---|--------|------|--------|
| ✅ 16 | **Reducer devolve efeitos.** `KillProcess`, `ExecuteDeviceOp` e `CreateSwapSubmit` são tratados por três mecanismos diferentes no `main.rs`, que relê o estado após o reducer. Proposta: `handle_action(..) -> Option<PlatformCommand>`; `run()` encolhe de ~100 linhas e some a lógica de negócio do `main`. Resolve parte do #4. | `src/main.rs:117-188`, `src/actions.rs`, `src/app/mod.rs:212` | P, E, B |
| ✅ 17 | **`CreateSwapRequest` tipado** no lugar de 5 parâmetros com dois `bool` (`activate_after` e `activate_only` formam um modo; `(true, true)` não significa nada) e do `#[allow(clippy::too_many_arguments)]`. `enum CreateSwapPlan { Full { activate_after }, ActivateOnly }`. | `src/platform/mod.rs:32-42`, `src/platform_bridge.rs:16-22`, `src/platform/linux/create_swap.rs:73` | P, E, B |
| ✅ 18 | **Modais como `Option`/`bool` soltos** (`confirm_action`, `confirm_off_delete`, `create_swap_modal`, `selected_process_detail`, `process_detail_confirm_kill`, `filter_mode`) permitem combinações ilegais, e a precedência mora na ordem dos `if` em `input.rs` e `ui/devices.rs`. Proposta: `enum Overlay`. | `src/app/mod.rs:43-59` | P |
| ✅ 19 | **Índices de passo do wizard duplicados** entre reducer (lista de 7 rótulos) e backend (`send(0..6)`). Proposta: `enum StepId` com `label()` e `ALL`. | `src/app/create_swap.rs:101-113`, `src/platform/linux/create_swap.rs:73-211` | P |
| ✅ 20 | **`Arc<Mutex<AppState>>` sem compartilhamento real**: só a task do `run` toca o estado. Trocar por `&mut AppState` elimina 6 `expect("state mutex poisoned")`. Atualizar o CLAUDE.md junto. | `src/main.rs:34,50,97,105,113,120,153` | E, B, A |
| ✅ 21 | **Probe de header de swap triplicado** (`probe_swap_file`, `probe_swap_device`, `check_target_file`); `parse_swap_header` devolve o tamanho que recebeu, melhor `is_swap_header(&[u8]) -> bool`. | `src/platform/swap_discovery.rs:20-42`, `src/platform/linux/mod.rs:202-221`, `src/platform/linux/create_swap.rs:222-232` | P |
| ✅ 22 | **Erros como `String`** (`StepStatus::Error`, `OpStatus::Error`, `run_cmd`, `check_disk_space`) e `color_eyre` na trait de plataforma. Proposta: `enum PlatformError` com `thiserror`, `eyre` só no `main`. | `src/platform/`, `src/platform_bridge.rs` | E, P |
| ✅ 23 | **`processes_active: AtomicBool`** leva estado de UI para a bridge. Proposta: `PlatformCommand::Collect { include_processes }`. | `src/main.rs:35,182-185`, `src/platform_bridge.rs:109` | A |
| ✅ 24 | **Newtypes só onde há risco**: `Pid` (o `pid as i32` em `kill` vira grupo de processos se negativo; usar `i32::try_from` e recusar pid 1 e o próprio), `SwapPriority` com faixa -1..=32767. Não vale para índices. | `src/platform/linux/mod.rs:124` | P, E, B |
| ✅ 25 | **`pub mod linux;` sem `#[cfg(target_os = "linux")]`**: os stubs de macOS, Windows e BSD nunca compilariam. | `src/platform/mod.rs:4` | B |
| ✅ 26 | **Higiene**: `Tab`, `DeviceOpKind`, `SwapKind`, `SortColumn` sem `Copy` (gera `.clone()` por tecla); `SelectTab(usize)` com números mágicos; `#[allow(dead_code)]` sem motivo em `input.rs:447`; `Cargo.toml` sem `[lints]` (`unwrap_used`, `cast_possible_truncation`, `redundant_clone`). | vários | B, P |

## Prioridade 4: performance

| # | Achado | Onde | Skills |
|---|--------|------|--------|
| ✅ 27 | **Render a 30fps reconstrói tudo**: `Row` de todos os processos (não só os visíveis), dois `Vec` de até 3600 pontos no overview, `to_lowercase` por processo no filtro, e `draw` incondicional. Proposta: `skip(offset).take(height)`, pontos do gráfico calculados no snapshot, flag `dirty`. | `src/ui/processes.rs:136-171`, `src/ui/overview.rs:137-155`, `src/main.rs:112-115`, `src/app/mod.rs:96-109` | B, A |
| ✅ 28 | **Snapshot clonado e guardado de novo**: `devices.clone()` e `processes.clone()` por segundo, depois `current = Some(snapshot)`. Usar `mem::take` ou destruturar. | `src/app/snapshot.rs:14-15` | E, B, P |
| ✅ 29 | **`ioctl BLKGETSIZE64` hardcoded** (só vale com `size_t` de 8 bytes); `file.seek(SeekFrom::End(0))` dá o tamanho sem `unsafe`. | `src/platform/linux/mod.rs:224-234` | E |
| ✅ 30 | **Estilos repetidos na UI** (49× `fg(Color::DarkGray)`) e dois `centered_rect` com semânticas diferentes. Centralizar em `ui/design.rs`. | `src/ui/` | P |

## Testes (rust-testing)

| # | Lacuna | Onde | Teste sugerido |
|---|--------|------|----------------|
| ✅ T1 | `cursor_visual_col` só testado com ASCII, e `src/ui/` está fora da cobertura do CI | `src/ui/create_swap.rs:383-392` | proptest `never_panics(s in ".*", n)` e caso fixo `("éé", 1) == 1` |
| ✅ T2 | `handle_device_op` só cobre `On`; o mock sempre devolve `Ok` | `src/platform_bridge.rs:132-154,223-228` | `off_and_delete_keeps_file_when_swap_off_fails`, `delete_only_does_not_call_swap_off`, `device_op_error_sets_op_status_error` |
| ✅ T3 | `run_create_swap_steps` sem nenhum teste | `src/platform/linux/create_swap.rs:74-213` | `step1_refuses_to_overwrite_regular_non_swap_file`, `existing_swap_file_emits_confirm_activate_only`, `step0_errors_when_parent_dir_missing` (sem rodar `fallocate`/`mkswap`/`swapon` de verdade) |
| ✅ T4 | `create_swap_does_not_block_collect` é vacuoso: o `Receiver` default já nasce fechado | `src/platform_bridge.rs:446-478` | mock que mantém o `Sender` aberto; `create_swap_forwards_progress_actions` |
| ✅ T5 | `compute_path_completions` depende de `/` e `/tmp` reais; `.all()` sobre Vec vazio passa sem afirmar nada | `src/input.rs:853-887` | diretório temporário com `swap_a`, `swap_b`, `swapdir/`; valor esperado fixo |
| ✅ T6 | Testes de truncamento copiam a lógica de produção e testam a cópia | `src/ui/create_swap.rs:408-440` | extrair `truncate_tail(path, max)` e testar com literais |
| ✅ T7 | Nenhum teste de render com `TestBackend` | `src/ui/` | `render_does_not_panic_for_each_tab` em 120x40, 40x8 e 1x1 |
| ✅ T8 | Proptest falta em `parse_swap_header`, `detect_fs_type` e `parse_swap_line` (`total_kb * 1024` sem `checked_mul`) | `src/platform/types.rs:101`, `src/platform/linux/` | propriedades de "nunca dá panic" e de prefixo de mount |
| ✅ T9 | `swap_discovery` usa nomes fixos no `temp_dir()` e apaga depois dos asserts | `src/platform/swap_discovery.rs:132-259` | `TempDir` RAII em `#[cfg(test)]` com pid + contador |
| ✅ T10 | Reducers sem teste: `handle_create_swap_input_event`, `submit_activate_only`, bordas de prioridade (-1, 32767, 32768), `StepUpdate` fora de faixa | `src/app/create_swap.rs` | um teste por caso |
| ✅ T11 | Asserts tautológicos: `is_root == geteuid().is_root()`, testes de `Layout` do ratatui e de constante | `src/app/mod.rs:325`, `src/ui/*` | apagar |
| ✅ T12 | CI: piso de 70% (skill recomenda 80), regex de exclusão sem âncora (`src/(main\|tui\|ui/.*)`) | `.github/workflows/ci.yml:58` | subir após T2, T3 e T5; `^src/...` |

## Pontos positivos (consenso dos cinco)

- A separação de camadas do CLAUDE.md é real no código: reducer puro, `ui/` só leitura, `platform/` sem conhecer `Action`, bridge isolando I/O numa thread. As exceções são `input.rs` (#14) e o `run()` do `main.rs` (#16).
- Os 4 blocos `unsafe` são pequenos, confinados ao backend Linux, com `// SAFETY:` correto e checagem do código de retorno. Não há `unwrap`/`expect` em produção fora do `main.rs`.
- Parsers puros (`parse_proc_swaps`, `parse_status`, `parse_stat_*`, `detect_fs_type`) com fixtures em string e proptest; 219 testes em 0,02s, sem `sleep`, bridge testada com mock de `PlatformProvider`.

## Ordem sugerida de ataque

1. Correções pontuais de bug, cada uma com seu teste: #1 (+T1), #5, #2, #4 (+T10), #6 (+T3), #9.
2. Endurecimento da criação de swap: #3, #7, #8 (+T2).
3. Refatoração de efeitos: #16 + #17, que destrava #20 e simplifica #4 e #14.
4. O resto conforme dor real (performance só se o uso de CPU incomodar).
