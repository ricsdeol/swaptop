# swaptop — Architecture & Module Diagrams

## 1. Visão Geral das Camadas

```mermaid
flowchart TD
    TERM["Terminal<br/>teclas · resize · sinais"]
    MAIN["main.rs · loop tokio::select!<br/>cli.rs · shutdown.rs · tui.rs"]
    REPORT["report/ · swaptop report<br/>ReportSession · lines · summary"]
    INPUT["input.rs<br/>resolve_key → Action"]
    APP["app/ · reducer puro<br/>mod · snapshot · devices<br/>processes · create_swap · boot · tuning"]
    UI["ui/ · render somente leitura<br/>overview · processes · process_detail<br/>devices · tuning · create_swap<br/>create_swap_hints · statusbar"]
    BRIDGE["platform_bridge.rs<br/>thread dedicada"]
    PLATFORM["platform/<br/>PlatformProvider · types · error<br/>swap_discovery · path_completions<br/>fstab · boot · swap_target"]
    LINUX["platform/linux/<br/>proc_reader · create_swap<br/>swap_syscalls · inactive_cache<br/>atomic_write · boot_origin · fstab_file<br/>target_inspection"]

    TERM -->|"evento"| MAIN
    MAIN <-->|"KeyEvent ⇄ Action"| INPUT
    MAIN <-->|"Action ⇄ PlatformCommand"| APP
    MAIN <-->|"PlatformCommand ⇄ Action"| BRIDGE
    BRIDGE --> PLATFORM
    PLATFORM --> LINUX
    MAIN -->|"render sob demanda, teto 30 fps"| UI
    MAIN <-->|"Action ⇄ JSON Lines (sem TUI)"| REPORT
    REPORT -.->|"dirige o reducer"| APP
    UI -.->|"lê &AppState"| APP
```

Cada caixa é uma camada; os módulos dentro dela estão listados no rótulo. O `swaptop report` usa o mesmo bridge e o mesmo reducer sem a TUI: o `main` só faz o `select!` e a `ReportSession` decide o que imprimir (ver `docs/report.md` e o ADR 0004). O detalhe de cada tela fica na seção 3 e os backends na seção 4.

---

## 2. Fluxo de Dados Principal

```mermaid
sequenceDiagram
    participant User
    participant main as main.rs
    participant input as input.rs
    participant app as AppState (reducer)
    participant bridge as PlatformBridge (thread)
    participant platform as PlatformProvider
    participant ui as ui/ (render)

    User->>main: KeyEvent
    main->>input: resolve_key(event, &KeyContext)
    input-->>main: Option<Action>
    main->>app: handle_action(Action)
    app-->>main: Option<PlatformCommand>

    Note over main,bridge: o reducer decide o efeito, o main só repassa
    main->>app: handle_action(Tick) a cada 1s
    app-->>main: Some(Collect { include_processes })
    main->>bridge: PlatformCommand::Collect { include_processes }
    bridge->>platform: system_ram / system_swap / swap_devices / process_list
    platform-->>bridge: data
    bridge->>main: Action::UpdateSnapshot(MemSnapshot)
    main->>app: handle_action(UpdateSnapshot)
    app->>app: apply_snapshot (snapshot.rs)

    Note over main,app: toda Action marca needs_redraw, assim como tecla e resize
    main->>app: take_redraw()
    main->>ui: render(frame, &AppState) só se houve mudança, no máximo 30 fps
```

---

## 3. Relação UI → Platform por Tela

### 3.1 Overview

```mermaid
flowchart LR
    subgraph UI
        OVER["ui/overview.rs"]
        G["render_gauges<br/>RAM gauge · Swap gauge"]
        C["render_chart<br/>Memory History chart"]
        D["render_device_summary"]
        HV["health.rs<br/>Verdict · boxes PSI/atividade"]
        TB["render_tabbar<br/>badge de pressão, em todas as abas"]
    end

    subgraph State
        AS["AppState"]
        RAM["ram_history: UsageHistory<br/>pontos s · % prontos"]
        SWAP["swap_history: UsageHistory<br/>pontos s · % prontos"]
        CUR["current: MemoryUsage<br/>ram.percent · swap.percent · available"]
        HLT["health: MemoryHealth<br/>PSI · taxas · séries"]
        VRD["verdict: Option&lt;Verdict&gt;<br/>None até o primeiro snapshot"]
        DEVS["devices: Vec&lt;SwapDevice&gt;"]
    end

    subgraph Platform
        PF["PlatformProvider"]
        LX["LinuxBackend<br/>system_ram / system_swap<br/>swap_devices"]
        SI["SwapInfo<br/>total · used · percent"]
        SD["SwapDevice<br/>path · total · used · kind"]
        KS["KernelMemoryStats<br/>available · PSI · contadores vmstat"]
    end

    OVER --> G
    OVER --> C
    OVER --> D
    OVER --> HV
    TB --> VRD
    HV --> HLT
    HV --> VRD
    G --> CUR
    C --> RAM
    C --> SWAP
    D --> DEVS
    AS --> RAM
    AS --> SWAP
    AS --> CUR
    AS --> DEVS
    AS --> HLT
    AS --> VRD
    HLT --> KS
    CUR --> SI
    DEVS --> SD
    LX --> BRG["platform_bridge.rs → main.rs<br/>handle_action"]
    BRG -->|"Action::UpdateSnapshot"| AS
    LX -.->|"implements"| PF
```

**Dados consumidos:**
| Widget | Campo de `AppState` | Tipo de plataforma |
|---|---|---|
| RAM gauge | `current.ram.percent` | `SwapInfo` |
| Swap gauge | `current.swap.percent` | `SwapInfo` |
| RAM gauge (avail) | `current.available` | `KernelMemoryStats.available` |
| Verdict e badge | `verdict` (`Verdict::assess(&health, &current.swap)`) | — |
| Linha do maior swap-out no veredito | `biggest_swap_out()` (só com o veredito em watch ou high; o reducer coleta processos em qualquer aba nesse caso) | `ProcessRow.swap` (`VmSwap`), taxa de `process_history` |
| Boxes de PSI e de atividade de swap | `health.pressure`, `health.activity`, séries `health.*` | `KernelMemoryStats.pressure`, `.counters` (taxas calculadas no reducer) |
| History chart | `ram_history.points()`, `swap_history.points()` | `&[(f64, f64)]` (segundos desde o início, % do total atual), calculados no `apply_snapshot` |
| Device summary | `devices` | `Vec<SwapDevice>` |
| Statusbar | `start_time`, `devices.len()` | — |

---

### 3.2 Processes

```mermaid
flowchart LR
    subgraph UI
        PROC["ui/processes.rs"]
        TBL["render_table<br/>PID · Name · User · RSS · Swap · CPU"]
        FLT["render_filter_bar"]
        FOOT["hints()<br/>shown by statusbar"]
        DET["ui/process_detail.rs<br/>overlay modal"]
    end

    subgraph State
        AS["AppState"]
        PROCS["processes: Vec&lt;ProcessRow&gt;<br/>visible_rows: índices filtrados"]
        FILT["filter_text · Overlay::Filter"]
        SORT["sort_column · sort_direction"]
        SEL["selected_row"]
        DETAIL["Overlay::ProcessDetail { pid, confirm_kill }"]
        PHIST["process_history: HashMap&lt;u32, ProcessHistory&gt;"]
    end

    subgraph Platform
        PF["PlatformProvider"]
        LX["LinuxBackend"]
        PR["proc_reader.rs<br/>/proc/&lt;pid&gt;/status · VmSwap"]
        ROW["ProcessRow<br/>pid · name · user<br/>rss · swap · cpu_percent · threads"]
    end

    PROC --> TBL
    PROC --> FLT
    PROC --> FOOT
    TBL --> PROCS
    TBL --> SORT
    TBL --> SEL
    FLT --> FILT
    DET --> DETAIL
    DET --> PHIST
    PROCS --> ROW
    LX --> PR
    PR --> BRG["platform_bridge.rs → main.rs<br/>handle_action"]
    BRG -->|"Action::UpdateSnapshot"| AS
    AS --> PROCS
    AS --> FILT
    AS --> SORT
    LX -.->|"implements"| PF
```

**Ações de input → reducer:**
| Tecla | Action | Handler |
|---|---|---|
| `j` `k` / `↑` `↓` | `NavigateDown/Up` | `app/processes.rs` |
| `s` | `SortBy(next column)` | `app/processes.rs` |
| `/` | `EnterFilterMode` | `app/processes.rs` |
| `Esc` / `Enter` (filter open) | `ExitFilterMode` | `app/processes.rs` |
| `Backspace` (filter open) | `FilterBackspace` | `app/processes.rs` |
| `Enter` | `OpenSelectedProcessDetail` | `app/processes.rs` |

---

### 3.3 Devices

```mermaid
flowchart LR
    subgraph UI
        DEV["ui/devices.rs"]
        TBL["render_table<br/>Path · Type · Total · Used · Pri · Active · Boot"]
        FOOT["hints()<br/>shown by statusbar"]
        MOD["render_confirm<br/>ConfirmOp dialog"]
        DELMOD["render_off_delete_confirm"]
        CSMOD["ui/create_swap.rs<br/>overlay wizard"]
    end

    subgraph State
        AS["AppState"]
        DEVS["devices: Vec&lt;SwapDevice&gt;"]
        SEL["selected_device: usize"]
        CONF["Overlay::ConfirmDeviceOp(DeviceOpRequest)"]
        CONFOD["Overlay::ConfirmOffDelete"]
        DEVOP["device_op: Option&lt;RunningDeviceOp&gt;"]
        CSMODAL["Overlay::CreateSwap(Box&lt;CreateSwapModal&gt;)"]
        ROOT["is_root: bool"]
        BOOT["boot_origins: Option&lt;BootOrigins&gt;<br/>BootStatus por device"]
    end

    subgraph Platform
        PF["PlatformProvider"]
        LX["LinuxBackend"]
        DISC["swap_discovery.rs<br/>pattern-matched inactive files"]
        FSTAB["fstab.rs · boot_origin.rs · fstab_file.rs<br/>origem de boot e edição do /etc/fstab"]
        SOD["SwapDevice<br/>path · total · used<br/>priority · kind · active"]
        OPS["swap_on / swap_off<br/>swap_reset<br/>check_swap_file_deletable · delete_swap_file<br/>boot_origins · persist_swap · unpersist_swap"]
    end

    DEV --> TBL
    DEV --> FOOT
    DEV --> MOD
    DEV --> DELMOD
    DEV --> CSMOD
    TBL --> DEVS
    TBL --> SEL
    MOD --> CONF
    DELMOD --> CONFOD
    TBL --> DEVOP
    CSMOD --> CSMODAL
    DEVS --> SOD
    LX --> OPS
    LX --> DISC
    LX --> FSTAB
    LX --> BRG["platform_bridge.rs → main.rs<br/>handle_action"]
    BRG -->|"Action::UpdateSnapshot / DeviceOpUpdate / UpdateBootOrigins"| AS
    AS --> BOOT
    LX -.->|"implements"| PF
```

**Ações de input → reducer:**
| Tecla | Action | Handler |
|---|---|---|
| `j` `k` / `↑` `↓` | `DeviceDown/Up` | `app/devices.rs` |
| `a` | `RequestConfirm(On)` | `app/devices.rs` |
| `d` | `RequestConfirmOffDelete` (swap file) / `RequestConfirm(Off)` (others) | `app/devices.rs` |
| `r` | `RequestConfirm(Reset)` | `app/devices.rs` |
| `b` | `RequestBootEntry` (só root): abre `ConfirmDeviceOp` com `AddToFstab` ou `RemoveFromFstab`, ou explica por que não pode | `app/boot.rs` |
| `n` | `OpenCreateSwap` | `app/create_swap.rs` |
| `c` / `Enter` (confirmation) | `ExecuteDeviceOp` → `PlatformCommand::DeviceOp` | `app/devices.rs` → bridge |
| `Esc` (confirmation) | `CancelConfirm` / `CancelConfirmOffDelete` | `app/devices.rs` |
| `Space` (swap file confirmation) | `ToggleConfirmDeleteFile` | `app/devices.rs` |
| `f` (swap file confirmation, com linha no fstab e "delete" marcado) | `ToggleConfirmRemoveFstabLine` | `app/boot.rs` |

---

### 3.3b Tuning

A aba `4` lê os sysctls de memória pelo bridge ao entrar (`PlatformCommand::LoadTuning`) e depois de cada mudança, nunca a cada tick. A tabela estática, a validação de faixa e a resolução da coluna Persisted são puras (`platform/tuning/`), e a E/S de `/proc/sys`, `/sys/module/zswap` e `/etc/sysctl.d` fica em `platform/linux/tuning.rs`. Detalhes em [tuning.md](tuning.md).

| Tecla | Action | Handler |
|-------|--------|---------|
| `j` `k` / `↑` `↓` | `TuningDown/Up` | `app/tuning.rs` |
| `Enter` (root) | `TuningStartEdit` → `Overlay::TuningEdit` | `app/tuning.rs` |
| `Enter` (editor) | `TuningEditSubmit` → `PlatformCommand::ApplyTunables` | `app/tuning.rs` → bridge |
| `s` (root) | `TuningPersist` → `PlatformCommand::PersistTunable` | `app/tuning.rs` → bridge |
| `u` (root) | `TuningUndo` → `PlatformCommand::ApplyTunables` com os valores originais | `app/tuning.rs` → bridge |
| qualquer escrita | o bridge relê e envia `Action::TuningLoaded` | `platform_bridge.rs` |

---

### 3.4 Create Swap (modal wizard)

```mermaid
flowchart LR
    subgraph UI
        CS["ui/create_swap.rs"]
        FORM["render_form<br/>Path · Size · Unit · Priority<br/>ActivateAfter · OnBoot · Submit<br/>dicas de create_swap_hints.rs"]
        PROG["render_progress<br/>step list + status icons"]
        CONFIRM["render_confirm_activate_only"]
    end

    subgraph State
        AS["AppState"]
        MODAL["Overlay::CreateSwap(Box&lt;CreateSwapModal&gt;)"]
        MODE["CreateSwapMode<br/>Form · Progress · ConfirmActivateOnly"]
        STEPS["Vec&lt;CreateSwapStep&gt;<br/>name · status: StepStatus"]
    end

    subgraph WizardTypes["create_swap.rs (types)"]
        CWM["CreateSwapModal<br/>path · size · unit · priority<br/>activate_after · on_boot · target: TargetHints"]
        CSF["CreateSwapField<br/>focusable fields enum"]
        SU["SizeUnit — GiB · MiB"]
        CSS["CreateSwapStep<br/>StepId · StepStatus"]
    end

    subgraph Platform
        PF["PlatformProvider"]
        LX["LinuxBackend"]
        CSR["linux/create_swap.rs<br/>step runner thread"]
        PROG2["CreateSwapProgress<br/>StepId · StepStatus"]
        SS["StepStatus<br/>Pending · Running<br/>Done · Error"]
    end

    CS --> FORM
    CS --> PROG
    CS --> CONFIRM
    FORM --> MODAL
    PROG --> STEPS
    CONFIRM --> MODE
    MODAL --> CWM
    MODAL --> MODE
    STEPS --> CSS
    CSS --> SS
    LX --> CSR
    CSR -->|"CreateSwapJob callback"| BRIDGE
    BRIDGE -->|"Action::CreateSwapProgress"| MAINLOOP["main.rs<br/>handle_action"]
    MAINLOOP --> AS
    AS --> MODAL
    LX -.->|"implements"| PF

    subgraph Bridge
        BRIDGE["platform_bridge.rs<br/>one thread per CreateSwapJob<br/>cancelled on Shutdown, waited for at most 2s"]
    end
```

**Ações de input → reducer:**
| Tecla | Action | Handler |
|---|---|---|
| `↑` / `↓` | `CreateSwapFocusField(prev/next)` | `app/create_swap.rs` |
| chars (Path, Size, Priority) | `CreateSwapInputEvent` | `app/create_swap.rs` |
| `Tab` on Path | `RequestPathCompletions` → `PlatformCommand::ListPathCompletions` | bridge → `CreateSwapSetCompletions` |
| `↑` / `↓` / `Tab` (completions showing) | `CreateSwapCompletionMove(-1 / +1)` | `app/create_swap.rs` |
| `Enter` (completions showing) | `CreateSwapApplyCompletion` | `app/create_swap.rs` |
| `Esc` (completions showing) | `CreateSwapClearCompletions`, keeps the wizard open | `app/create_swap.rs` |
| `Space` on Unit / Activate / On boot | `CreateSwapToggleUnit` / `CreateSwapToggleActivate` / `CreateSwapToggleOnBoot` | `app/create_swap.rs` |
| (path parado por 250 ms) | `state.due_command(now)` chamado pelo `main` a cada frame → `PlatformCommand::InspectSwapTarget` | bridge → `CreateSwapTargetInspected` |
| (criação concluída com "On boot") | `CreateSwapProgress` devolve `PlatformCommand::PersistNewSwap` | bridge → `CreateSwapProgress(StepUpdate { Fstab })` |
| `Enter` on Submit | `CreateSwapSubmit` → reducer valida e devolve `PlatformCommand::CreateSwap(CreateSwapRequest)` | `app/create_swap.rs` → bridge → `linux/create_swap.rs` |
| `Esc` (form, activate-only prompt, or progress after every step succeeded) | `CloseCreateSwap` | `app/create_swap.rs` |
| `Esc` (progress with a failed step) | `CreateSwapReturnToForm` | `app/create_swap.rs` |
| `Esc` (progress while the creation runs) | nothing: `input.rs` emits no action and the reducer ignores `CloseCreateSwap` (`CreationOutcome::Running`) | `input.rs` → `app/create_swap.rs` |

---

## 4. Backends de Plataforma

```mermaid
graph TD
    FACT["platform/factory.rs<br/>detect"]
    TRAIT["PlatformProvider trait<br/>system_ram · system_swap<br/>swap_devices · process_list<br/>swap_on · swap_off · swap_reset<br/>check_swap_file_deletable · delete_swap_file<br/>boot_origins · persist_swap · unpersist_swap<br/>inspect_swap_target · prepare_create_swap · kill_process<br/>capabilities"]

    LINUX["LinuxBackend<br/>sysinfo · /proc · nix"]
    LINMOD["proc_reader.rs<br/>per-process VmSwap"]
    LINCOL["create_swap.rs<br/>target check · disk space · create 0600<br/>allocate · mkswap on the open fd · swapon<br/>checks the cancel token between steps"]
    LINDISC["swap_discovery.rs<br/>pattern-matched inactive swap files"]
    LINBOOT["boot_origin.rs · fstab_file.rs · atomic_write.rs<br/>target_inspection.rs<br/>origem de boot, edição atômica do fstab, dicas do wizard"]

    STUB["unsupported.rs<br/>UnsupportedBackend · Unsupported"]

    FACT -->|"cfg linux"| LINUX
    FACT -->|"cfg macos / windows / freebsd / openbsd"| STUB

    LINUX -.->|"implements"| TRAIT
    STUB -.->|"implements"| TRAIT

    LINUX --> LINMOD
    LINUX --> LINCOL
    LINUX --> LINDISC
    LINUX --> LINBOOT
```

---

## 5. Regras de Camadas (resumo)

```mermaid
graph LR
    UI["ui/"]:::ui -->|"read-only &AppState"| APP
    INPUT["input.rs"]:::input -->|"Option&lt;Action&gt;"| MAIN
    APP["app/ (reducer)"]:::app -->|"mutate AppState"| APP
    MAIN["main.rs"]:::main -->|"PlatformCommand"| BRIDGE
    BRIDGE["platform_bridge.rs"]:::bridge -->|"Action"| MAIN
    BRIDGE -->|"calls"| PLAT
    PLAT["platform/"]:::plat -->|"data types only"| BRIDGE

    UI -.->|"❌ no mutation"| APP
    INPUT -.->|"❌ no I/O"| PLAT
    APP -.->|"❌ no I/O"| PLAT
    MAIN -.->|"❌ no direct backend"| PLAT

    classDef ui fill:#1a3a5c,color:#7ec8e3
    classDef input fill:#2d4a1e,color:#a8d58d
    classDef app fill:#4a2d1e,color:#d5a88d
    classDef main fill:#3a1e4a,color:#c88dd5
    classDef bridge fill:#1e3a3a,color:#8dd5c8
    classDef plat fill:#3a3a1e,color:#d5d58d
```
