# Aba Tuning

A aba Tuning (`4`) lista os ajustes de memória e swap do kernel, mostra o valor atual, o padrão do kernel e onde cada valor fica salvo para o próximo boot, explica o item selecionado em linguagem natural e, para root, permite mudar o valor. Acima da tabela, o bloco Swap setup diz como o swap está montado e o que as regras do swaptop sugerem mudar.

![Tuning com vm.swappiness selecionado](screenshots/tuning.png)

## Bloco Swap setup

O título é `Swap setup: <arranjo>`, com os devices ativos e o zswap: `no swap`, `disk only`, `zswap + disk`, `zram only`, `zram + disk` ou `zram + zswap`. Cada conselho ocupa uma linha, `<o que fazer>: <evidência>`, cortada com `…` na largura, ou o bloco diz `No change suggested.`. Ele não aparece antes da primeira coleta.

O bloco só usa as linhas que sobram depois da tabela e do maior painel de explicação entre os ajustes, para a tabela não se mover ao trocar de linha. Quando não cabem todos os conselhos, a última linha diz `+N more: i explains` (com uma linha só, o primeiro conselho termina em `(+N more)`). Quando o bloco não cabe, o arranjo vai para o título da tabela, como `Kernel memory settings · swap: zram only, 2 suggestions` (ou `no change`), o que costuma acontecer em 80x24.

`k` na primeira linha da tabela leva o foco para o bloco (a borda acende, a da tabela quando o arranjo está no título) e `j` volta. Com o foco ali, `i` explica o arranjo, os números, a evidência, os passos e o custo de cada conselho, e `Enter` e `s` só avisam que não há o que mudar.

Um ajuste com valor sugerido mostra `15 → 180` na coluna Current, e o painel acrescenta `Suggested 180: <evidência>`. O `Enter` abre o editor já com o valor sugerido. O `s` continua salvando o valor atual.

## Conselhos sobre o arranjo do swap

| Regra | Quando | O que sugere |
|-------|--------|--------------|
| `zram_full_over_disk` | zram + disk, com zram na prioridade mais alta, zram com 95% ou mais, o disco com páginas e swap-in médio de 10 pg/s ou mais | zswap no lugar do zram (se o kernel o expõe) ou, com zram menor que metade da RAM, `zram-size = ram / 2` |
| `zram_with_zswap` | zram e zswap ligados juntos | com disco, tirar o zram; sem disco, `zswap.enabled=0` |
| `disk_without_zswap` | swap só em disco e zswap disponível | `zswap.enabled=1 zswap.compressor=zstd` |
| `no_swap_under_pressure` | sem swap, com PSI alto ou menos de 10% da RAM disponível | criar um swap file (tecla `n` na aba Devices) do tamanho que o assistente sugere |
| `low_swappiness_in_memory_swap` | zram ou zswap, `vm.swappiness` abaixo de 60, fora do caso de zram cheio transbordando | 180 com swap só em zram, 100 nos demais |
| `page_cluster_with_zram` | zram ativo e `vm.page-cluster` acima de 0 | 0 |
| `high_swappiness_disk_only` | swap só em disco e `vm.swappiness` acima de 100 | 60 |

Todo conselho traz evidência, linha exata, custo e fonte, e o swaptop não aplica nenhum ([ADR 0005](adr/0005-prescrever-com-fonte-e-evidencia-sem-aplicar.md)). Com `resume=` na linha de comando (hibernação), os conselhos que envolvem swap em disco avisam para mantê-lo com espaço para a RAM.

## O que cada ajuste faz

| Ajuste | Faixa aceita | Padrão | O que controla |
|--------|--------------|--------|----------------|
| `vm.swappiness` | 0 a 200 | 60 | Custo relativo de trocar memória de aplicativos para o swap em vez de descartar cache de arquivos. Acima de 100 o kernel prefere swap, e a documentação do kernel diz que valores além de 100 podem ser considerados para swap em memória (zram, zswap). |
| `vm.vfs_cache_pressure` | 0 a 10000 | 100 | Quão rápido o kernel recupera os caches de diretórios e inodes em relação ao cache de páginas. Em 0 eles nunca são recuperados e o sistema pode ficar sem memória. |
| `vm.watermark_scale_factor` | 1 a 3000 | 10 | Quanta memória livre o kswapd mantém e quando ele acorda, em frações de 0,01% da RAM. |
| `vm.page-cluster` | 0 a 31 | 3 | Readahead do swap em potência de dois: 0 lê 1 página por vez, 3 lê 8. |
| `vm.min_free_kbytes` | 1024 a 1048576 | auto | Memória que o kernel reserva para alocações de emergência. O kernel calcula o valor a partir da RAM até alguém escrever. |
| `zswap.enabled` | somente leitura | config | Liga o zswap, um cache comprimido em RAM na frente do dispositivo de swap. |
| `zswap.compressor` | somente leitura | config | Algoritmo de compressão do zswap. |
| `zswap.max_pool_percent` | somente leitura | 20 | Fatia máxima da RAM que o pool comprimido do zswap pode ocupar. |
| `zswap.shrinker_enabled` | somente leitura | config | Se o zswap escreve páginas frias do pool no dispositivo de swap quando há pressão de memória, antes de o pool atingir o limite. |
| `zswap.accept_threshold_percent` | somente leitura | 90 | Depois de bater no limite, o zswap só volta a aceitar páginas quando o pool cai para essa fatia do limite. |

As faixas vêm de `Documentation/admin-guide/sysctl/vm.rst` e da documentação do zswap. Algumas são limites do próprio kernel (`vm.swappiness`, `vm.watermark_scale_factor`), outras são limites de sanidade do swaptop, mais estreitos que os do kernel, para barrar um erro de digitação antes de chegar ao `/proc/sys`: o teto de `vm.vfs_cache_pressure` e de `vm.page-cluster`, e a faixa de `vm.min_free_kbytes` (a documentação avisa que abaixo de 1024 KB o sistema fica sujeito a deadlock, e que um valor alto demais causa OOM na hora). Quando o kernel não expõe um ajuste (sem zswap, por exemplo), o valor aparece como `-`.

O texto do item selecionado muda quando existe um dispositivo zram no snapshot: com zram o swap é barato e a explicação cita isso, com swap só em disco ela cita o custo do IO aleatório. Em `vm.swappiness`, com zswap ligado e sem zram, o texto diz que as páginas do pool ficam comprimidas na RAM. Um valor só é sugerido pelas regras acima, sempre com a fonte.

## De onde vem cada coluna

| Coluna | Fonte |
|--------|-------|
| Current | `/proc/sys/vm/...` para os sysctls e `/sys/module/zswap/parameters/...` para o zswap. |
| Default | Tabela estática do swaptop com o padrão do kernel (`auto` e `config` quando o valor depende da máquina ou do `.config` do kernel). |
| Persisted | Arquivo que define o valor no próximo boot, ou `kernel cmdline` para o zswap. |

### Como o Persisted é resolvido

O swaptop repete a precedência descrita em `sysctl.d(5)` para o `systemd-sysctl` (conferida no systemd 259), em função pura sobre o conteúdo dos arquivos (`platform/tuning/persisted.rs`):

1. Os diretórios são lidos nesta ordem de prioridade: `/etc/sysctl.d`, `/run/sysctl.d`, `/usr/local/lib/sysctl.d`, `/usr/lib/sysctl.d`.
2. Um arquivo com o mesmo nome em mais de um diretório vale só no de maior prioridade, e o de baixo é ignorado. Um arquivo vazio (ou um link para `/dev/null`) também mascara.
3. Os arquivos que sobraram são aplicados em ordem alfabética do **nome do arquivo**, misturando os diretórios.
4. A última atribuição de uma chave vence. Comentários (`#`, `;`), o prefixo `-` e a forma `vm/swappiness` são entendidos.
5. Globs (`vm.* = 10`) valem para todas as chaves que casam, uma chave com atribuição explícita nunca é afetada por um glob, `-vm.swappiness` (sem `=`) tira a chave dos globs, e entre globs o último definido vence. O swaptop casa `*` e `?`, não classes entre colchetes.

O `/etc/sysctl.conf` **não** entra: o `systemd-sysctl` não o lê. Em Debian e Ubuntu ele só vale quando é ligado por um link em `/etc/sysctl.d` (`99-sysctl.conf`), e nesse caso o link já é lido como qualquer arquivo do diretório. O `/lib/sysctl.d` também não entra, porque a documentação atual só lista os quatro diretórios acima.

Os parâmetros do zswap só persistem pela linha de comando do kernel (`/proc/cmdline`, por exemplo `zswap.enabled=1`), e a última ocorrência vence. Uma linha `zswap.enabled = 1` em `sysctl.d` não faz nada, e por isso o swaptop não a considera.

Nas linhas de sysctl, quando o valor persistido difere do valor atual, a coluna Persisted fica em amarelo e o painel de explicação avisa o que acontece no próximo boot. As linhas do zswap não são comparadas, porque a linha de comando escreve `1` onde o sysfs mostra `Y`.

## Teclas

| Tecla | Efeito |
|-------|--------|
| `j` / `k`, setas | Navega pela lista |
| `Enter` | Abre o campo de edição com o valor atual (só root). `Enter` aplica, `Esc` cancela |
| `s` | Salva o valor atual do item selecionado em `/etc/sysctl.d/90-swaptop.conf` (só root) |
| `u` | Restaura os valores que esta sessão mudou (só root) |

Sem root a aba é só leitura. `Enter`, `s` e `u` respondem com a mesma mensagem dos outros atalhos que exigem root (`Requires root — run: sudo swaptop`).

## Regras de escrita e segurança

- **Aplicar** escreve o valor em `/proc/sys`, depois de validar a faixa. Um valor fora da faixa ou que não é um número inteiro mantém o campo aberto e mostra o motivo na barra de status, sem tocar no kernel. A escrita abre o arquivo sem criar, então um ajuste que o kernel não tem falha em vez de virar um arquivo comum.
- **Salvar (`s`)** grava somente `/etc/sysctl.d/90-swaptop.conf`, de forma atômica: arquivo temporário no mesmo diretório, `fsync`, `rename` sobre o destino e `fsync` do diretório, com modo `0644`. O conteúdo existente é preservado: a linha da chave é trocada no lugar e as demais linhas ficam como estão, então salvar um item não apaga o que foi salvo antes. O `s` salva o valor **atual** do item selecionado, aplique-o antes com `Enter` se quiser outro valor. Em `vm.min_free_kbytes`, cujo padrão é calculado pelo kernel (`auto`), salvar fixa o valor calculado de hoje.
- **O nome do arquivo perde para quem vem depois.** Como a ordem é alfabética, um `99-zram.conf` sobrescreve o `90-swaptop.conf` no boot. Depois de salvar, o swaptop relê o Persisted e, se outro arquivo com valor diferente ganha, mostra na barra de status `saved to ..., but ... sets it later and wins at boot`. O arquivo foi gravado, mas o valor que vale no boot é o do outro. Edite ou remova a linha do outro arquivo.
- **Desfazer (`u`)** restaura os valores que a sessão mudou, usando o valor da primeira leitura da aba na sessão (o baseline é guardado quando a aba carrega, não no primeiro `Enter`). Ele não mexe em arquivo: o que já foi salvo em `90-swaptop.conf` continua salvo.
- **zswap é só leitura.** O `systemd-sysctl` só aplica `/proc/sys`, então gravar `zswap.*` em `sysctl.d` não teria efeito. `Enter` e `s` num item do zswap explicam que o ajuste persiste na linha de comando do kernel.
- A leitura roda na thread do bridge ao entrar na aba e depois de cada mudança, não a cada tick. Cada escrita é seguida de uma releitura, então a tela mostra o que o kernel guarda e não o que foi pedido. O valor aparece como aplicado assim que você confirma, e a releitura corrige a tela se o kernel recusou a escrita.
- O swaptop nunca muda nada sozinho: toda escrita parte de uma tecla do usuário rodando como root.

Em terminais baixos a tabela cede linhas (e rola para manter o item selecionado visível) para que a explicação continue legível, e em colunas estreitas o caminho do Persisted perde o começo e mantém o nome do arquivo.

## Limitações

- Só Linux. Nas outras plataformas a aba abre vazia e a barra de status avisa que o ajuste do kernel não é suportado.
- Sem presets: os valores sugeridos vêm das regras acima, um ajuste por vez, e nada é aplicado sozinho.
- O `s` não cria diretórios além de `/etc/sysctl.d` e o casamento de glob na coluna Persisted não cobre classes entre colchetes.
