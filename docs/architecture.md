# swaptop — Architecture & Module Diagrams

## 1. Visão Geral das Camadas

```mermaid
graph TD
    subgraph Input["Input Layer"]
        KB["Keyboard Events<br/>crossterm::event"]
    end

    subgraph Core["Core / Orchestration"]
        MAIN["main.rs<br/>tokio::select! loop"]
        INPUT["input.rs<br/>resolve_key → Option&lt;Action&gt;"]
        ACTION["actions.rs<br/>Action enum"]
    end

    subgraph App["App Layer — Reducer"]
        APPMOD["app/mod.rs<br/>AppState struct"]
        APPSNAP["app/snapshot.rs<br/>apply_snapshot"]
        APPDEV["app/devices.rs<br/>device nav + confirmations"]
        APPPROC["app/processes.rs<br/>table nav, sort, filter"]
        APPCREATE["app/create_swap.rs<br/>wizard modal handlers"]
    end

    subgraph UI["UI Layer — Read-only"]
        UIMOD["ui/mod.rs<br/>render dispatcher"]
        UIOVER["ui/overview.rs"]
        UIPROC["ui/processes.rs"]
        UIDEV["ui/devices.rs"]
        UICREATE["ui/create_swap.rs"]
        UISTATUS["ui/statusbar.rs"]
        UIPD["ui/process_detail.rs"]
        DESIGN["ui/design.rs<br/>tokens / constants"]
    end

    subgraph Bridge["Platform Bridge"]
        BRIDGE["platform_bridge.rs<br/>std::thread"]
        CMDS["commands.rs<br/>PlatformCommand"]
    end

    subgraph Platform["Platform Layer"]
        PFMOD["platform/mod.rs<br/>PlatformProvider trait"]
        PFTYPES["platform/types.rs<br/>SwapInfo · SwapDevice<br/>ProcessRow · MemSnapshot"]
        PFFACT["platform/factory.rs<br/>detect() → Box&lt;dyn PlatformProvider&gt;"]
        PFDISC["platform/swap_discovery.rs<br/>is_swap_header · inactive files"]
        PFERR["platform/error.rs<br/>PlatformError"]
        PFCOMP["platform/path_completions.rs"]
    end

    subgraph OS["OS Backends"]
        LINUX["platform/linux/mod.rs<br/>LinuxBackend"]
        LINPROC["platform/linux/proc_reader.rs<br/>/proc/pid/status · VmSwap"]
        LINCOL["platform/linux/create_swap.rs<br/>step runner"]
        LINSYS["platform/linux/swap_syscalls.rs<br/>swapon · swapoff"]
        LINCACHE["platform/linux/inactive_cache.rs<br/>15s cache"]
        MACOS["platform/macos.rs<br/>MacosBackend"]
        BSD["platform/bsd.rs<br/>BsdBackend"]
        WIN["platform/windows.rs<br/>WindowsBackend"]
    end

    KB --> MAIN
    MAIN --> INPUT
    INPUT --> ACTION
    ACTION --> MAIN
    MAIN -->|"handle_action()"| APPMOD
    APPMOD -->|"Option of PlatformCommand"| CMDS
    CMDS --> MAIN
    APPMOD --> APPSNAP
    APPMOD --> APPDEV
    APPMOD --> APPPROC
    APPMOD --> APPCREATE
    MAIN -->|"PlatformCommand"| BRIDGE
    BRIDGE -->|"Action"| MAIN
    BRIDGE --> PFMOD
    BRIDGE --> PFCOMP
    PFMOD --> PFERR
    PFFACT --> PFMOD
    PFMOD --> LINUX
    PFMOD --> MACOS
    PFMOD --> BSD
    PFMOD --> WIN
    LINUX --> LINPROC
    LINUX --> LINCOL
    LINUX --> PFDISC
    LINUX --> LINSYS
    LINUX --> LINCACHE
    LINCOL --> LINSYS
    PFMOD --> PFTYPES
    UIMOD --> UIOVER
    UIMOD --> UIPROC
    UIMOD --> UIDEV
    UIMOD --> UISTATUS
    UIMOD --> UIPD
    UIDEV --> UICREATE
    UIMOD -.->|"read &AppState"| APPMOD
    APPMOD -.->|"read types"| PFTYPES
```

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

    main->>ui: render(frame, &AppState) — 30 fps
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
    end

    subgraph State
        AS["AppState"]
        RAM["ram_history<br/>VecDeque&lt;Instant·u64&gt;"]
        SWAP["swap_history<br/>VecDeque&lt;Instant·u64&gt;"]
        CUR["current: MemSnapshot<br/>ram.percent · swap.percent"]
        DEVS["devices: Vec&lt;SwapDevice&gt;"]
    end

    subgraph Platform
        PF["PlatformProvider"]
        LX["LinuxBackend<br/>system_ram / system_swap<br/>swap_devices"]
        SI["SwapInfo<br/>total · used · percent"]
        SD["SwapDevice<br/>path · total · used · kind"]
    end

    OVER --> G
    OVER --> C
    OVER --> D
    G --> CUR
    C --> RAM
    C --> SWAP
    D --> DEVS
    AS --> RAM
    AS --> SWAP
    AS --> CUR
    AS --> DEVS
    CUR --> SI
    DEVS --> SD
    LX -->|"via bridge → Action::UpdateSnapshot"| AS
    LX -.->|"implements"| PF
```

**Dados consumidos:**
| Widget | Campo de `AppState` | Tipo de plataforma |
|---|---|---|
| RAM gauge | `current.ram.percent` | `SwapInfo` |
| Swap gauge | `current.swap.percent` | `SwapInfo` |
| History chart | `ram_history`, `swap_history` | `VecDeque<(Instant, u64)>` |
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
        FOOT["render_footer<br/>sort hint · row count"]
        DET["ui/process_detail.rs<br/>overlay modal"]
    end

    subgraph State
        AS["AppState"]
        PROCS["processes: Vec&lt;ProcessRow&gt;"]
        FILT["filter_text · Overlay::Filter"]
        SORT["sort_col · sort_dir"]
        SEL["selected_row"]
        DETAIL["Overlay::ProcessDetail { pid, confirm_kill }"]
        PHIST["process_history: HashMap&lt;u32, ProcessHistory&gt;"]
    end

    subgraph Platform
        PF["PlatformProvider"]
        LX["LinuxBackend"]
        PR["proc_reader.rs<br/>/proc/&lt;pid&gt;/status · VmSwap"]
        ROW["ProcessRow<br/>pid · name · user<br/>rss · swap · cpu_pct · threads"]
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
    PR -->|"Action::UpdateSnapshot"| AS
    AS --> PROCS
    AS --> FILT
    AS --> SORT
    LX -.->|"implements"| PF
```

**Ações de input → reducer:**
| Tecla | Action | Handler |
|---|---|---|
| `↑` / `↓` | `NavigateUp/Down` | `app/processes.rs` |
| `s` / `S` | `SortBy(col)` | `app/processes.rs` |
| `/` | `EnterFilterMode` | `app/processes.rs` |
| `Esc` | `ExitFilterMode` | `app/processes.rs` |
| `Enter` | `OpenSelectedProcessDetail` | `app/processes.rs` |

---

### 3.3 Devices

```mermaid
flowchart LR
    subgraph UI
        DEV["ui/devices.rs"]
        HDR["render_header"]
        TBL["render_table<br/>Path · Type · Total · Used · Pri · Active"]
        FOOT["render_footer"]
        MOD["render_confirm<br/>ConfirmOp dialog"]
        DELMOD["render_off_delete_confirm"]
        CSMOD["ui/create_swap.rs<br/>overlay wizard"]
    end

    subgraph State
        AS["AppState"]
        DEVS["devices: Vec&lt;SwapDevice&gt;"]
        SEL["selected_dev: usize"]
        CONF["Overlay::ConfirmDeviceOp(PendingDeviceOp)"]
        CONFOD["Overlay::ConfirmOffDelete"]
        DEVOP["device_op: Option&lt;RunningDeviceOp&gt;"]
        CSMODAL["Overlay::CreateSwap(Box&lt;CreateSwapModal&gt;)"]
        ROOT["is_root: bool"]
    end

    subgraph Platform
        PF["PlatformProvider"]
        LX["LinuxBackend"]
        DISC["swap_discovery.rs<br/>pattern-matched inactive files"]
        SOD["SwapDevice<br/>path · total · used<br/>priority · kind · active"]
        OPS["swap_on / swap_off<br/>swap_reset"]
    end

    DEV --> HDR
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
    LX -->|"Action::UpdateSnapshot / DeviceOpUpdate"| AS
    LX -.->|"implements"| PF
```

**Ações de input → reducer:**
| Tecla | Action | Handler |
|---|---|---|
| `↑` / `↓` | `DeviceUp/Down` | `app/devices.rs` |
| `a` | `RequestConfirm(On)` | `app/devices.rs` |
| `d` | `RequestConfirm(Off)` | `app/devices.rs` |
| `r` | `RequestConfirm(Reset)` | `app/devices.rs` |
| `Enter` | `ExecuteDeviceOp` | `app/devices.rs` → bridge |
| `n` | `OpenCreateSwap` | `app/create_swap.rs` |
| `Esc` | `CancelConfirm` | `app/devices.rs` |

---

### 3.4 Create Swap (modal wizard)

```mermaid
flowchart LR
    subgraph UI
        CS["ui/create_swap.rs"]
        FORM["render_form<br/>Path · Size · Unit · Priority<br/>ActivateAfter · Submit"]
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
        CWM["CreateSwapModal<br/>path · size · unit · priority<br/>activate_after"]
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
    BRIDGE -->|"Action::CreateSwapProgress"| AS
    AS --> MODAL
    LX -.->|"implements"| PF

    subgraph Bridge
        BRIDGE["platform_bridge.rs<br/>one thread per CreateSwapJob"]
    end
```

**Ações de input → reducer:**
| Tecla | Action | Handler |
|---|---|---|
| `Tab` | `CreateSwapFocusField(next)` | `app/create_swap.rs` |
| chars | `CreateSwapInputEvent` | `app/create_swap.rs` |
| `u` | `CreateSwapToggleUnit` | `app/create_swap.rs` |
| `Space` | `CreateSwapToggleActivate` | `app/create_swap.rs` |
| `Enter` on Submit | `CreateSwapSubmit` → reducer valida e devolve `PlatformCommand::CreateSwap(CreateSwapRequest)` | `app/create_swap.rs` → bridge → `linux/create_swap.rs` |
| `Esc` | `CloseCreateSwap` | `app/create_swap.rs` |
| `b` (on progress) | `CreateSwapReturnToForm` | `app/create_swap.rs` |

---

## 4. Backends de Plataforma

```mermaid
graph TD
    FACT["platform/factory.rs<br/>detect"]
    TRAIT["PlatformProvider trait<br/>system_ram · system_swap<br/>swap_devices · process_list<br/>swap_on · swap_off · swap_reset<br/>prepare_create_swap · kill_process<br/>capabilities"]

    LINUX["LinuxBackend<br/>sysinfo · /proc · nix"]
    LINMOD["proc_reader.rs<br/>per-process VmSwap"]
    LINCOL["create_swap.rs<br/>create 0600 · allocate · mkswap · swapon"]
    LINDISC["swap_discovery.rs<br/>pattern-matched inactive swap files"]

    MACOS["MacosBackend<br/>vm_stat · sysctl"]
    BSD["BsdBackend<br/>kvm · swapctl"]
    WIN["WindowsBackend<br/>GlobalMemoryStatusEx"]

    FACT -->|"cfg linux"| LINUX
    FACT -->|"cfg macos"| MACOS
    FACT -->|"cfg freebsd / openbsd"| BSD
    FACT -->|"cfg windows"| WIN

    LINUX -.->|"implements"| TRAIT
    MACOS -.->|"implements"| TRAIT
    BSD -.->|"implements"| TRAIT
    WIN -.->|"implements"| TRAIT

    LINUX --> LINMOD
    LINUX --> LINCOL
    LINUX --> LINDISC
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
