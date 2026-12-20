# 0003. Editar o `/etc/fstab` uma linha por vez, de forma atômica

## Status

Aceito

## Contexto

Um swap file criado pelo wizard some do swap no próximo reboot, a menos que algo o traga de volta. O caminho usual é uma linha no `/etc/fstab`, só que esse arquivo decide se a máquina sobe: uma linha de swap para um arquivo que não existe mais faz o boot esperar pelo timeout do device, e um arquivo gravado pela metade pode impedir o boot. O swaptop roda como root e passaria a editar um arquivo que não é dele. As outras duas formas de trazer um swap de volta, uma unit `.swap` do systemd e o zram-generator, já existem na máquina e têm dono próprio.

## Decisão

- **Só uma linha, e só uma que o swaptop consiga associar exatamente ao device.** A edição é uma função pura sobre os bytes do arquivo (`platform::fstab`): acrescenta uma linha no fim ou corta uma. Todos os outros bytes são copiados como estavam: comentários, linhas em branco, tabs, ordem e a falta do `\n` final sobrevivem. Nada é reserializado a partir de um modelo, porque qualquer normalização é uma mudança que o usuário não pediu num arquivo que ele talvez mantenha à mão.
- **Uma linha só é cortada quando nomeia o device.** O caminho, um symlink para ele (`/dev/disk/by-uuid/...`, que é como o instalador do Ubuntu escreve) e `UUID=`, `LABEL=`, `PARTUUID=` e `PARTLABEL=` resolvidos por `/dev/disk/by-*` contam. Duas linhas que casam, ou uma linha que não resolve para o device, fazem o swaptop recusar com uma mensagem, em vez de adivinhar.
- **Recusa quando já existe uma entrada com outra especificação.** Se o device já tem uma linha escrita de outro jeito (por exemplo `UUID=` para um device que o usuário pediu por caminho), o swaptop não cria uma segunda: recusa e mostra a linha existente. Uma duplicata esconde qual das duas linhas vale, e editar uma delas depois não muda o que a outra faz. No wizard, um arquivo que já tem linha, de qualquer forma, conta como persistido.
- **A linha nova é `<caminho>  none  swap  defaults[,pri=N]  0  0`.** O caminho é o listado em `/proc/swaps`, inclusive para partições, e a prévia que o usuário confirma e a linha gravada saem da mesma função (`swap_line`). `pri=` só é escrito de 0 para cima, porque as prioridades negativas são escolhas do próprio kernel. Espaços e barras invertidas são escapados como o fstab(5) pede, e um caminho com caractere de controle é recusado.
- **Escrita atômica.** Arquivo temporário no mesmo diretório (`O_EXCL` e `O_NOFOLLOW`), dono e bits de permissão copiados do original, `fsync`, `rename` sobre `/etc/fstab` e `fsync` do diretório. Um guard remove o temporário em qualquer falha anterior ao `rename`. Esse é o mesmo padrão que a aba Tuning usa para o `90-swaptop.conf` (ADR 0002), então os dois passam pelo mesmo helper (`platform/linux/atomic_write.rs`) em vez de duas cópias. Um `/etc/fstab` que seja symlink é recusado, porque o `rename` trocaria o link e não o arquivo.
- **O arquivo é relido logo antes de editar**, então um diff confirmado minutos antes é conferido contra o conteúdo de agora.
- **Backup uma vez por sessão.** A primeira alteração da sessão salva o arquivo como estava em `/etc/fstab.swaptop.bak` (também de forma atômica, com o mesmo dono e modo). As alterações seguintes da mesma sessão mantêm esse backup, e uma sessão nova o sobrescreve com o arquivo que encontrou. A confirmação mostra o caminho do backup.
- **Quando se apaga o arquivo de swap, a linha sai antes do arquivo.** A ordem é `swapoff`, linha, arquivo. Depois do `unlink` o caminho não resolve mais, e uma linha escrita por um symlink não seria encontrada. Se a linha não puder ser removida, o arquivo fica e a mensagem diz isso. O contrário deixaria uma linha órfã e o próximo boot esperando.
- **As outras origens são só leitura.** A unit `.swap` e o zram-generator aparecem na coluna Boot (`systemd`, `zram-gen`) e o `b` recusa mexer neles, dizendo quem os cria. As units em `/run/systemd/generator` não contam como origem: elas são geradas a partir do próprio fstab e da configuração do zram-generator, que são lidos diretamente. Um zram que nenhuma origem explica aparece como `?`, nunca como `✗ lost`, porque cada distribuição tem o seu jeito de criá-lo, e o `b` o recusa: uma linha para `/dev/zram0` não recriaria o device.

## Alternativas descartadas

- **Uma unit `.swap` própria do swaptop.** Evitaria tocar no `/etc/fstab`, mas cria uma segunda fonte de verdade que `swapon --show` e o fstab não mostram juntas, exige `systemctl daemon-reload` e `enable`, e o usuário que olha o fstab não descobre de onde o swap vem. O fstab continua sendo onde o usuário procura.
- **Um arquivo em `/etc/fstab.d`.** O `/etc/fstab.d` não existe no util-linux nem no systemd: o `systemd-fstab-generator` e o `mount -a` só leem o `/etc/fstab`, então a linha nunca seria lida no boot.
- **Reserializar o fstab a partir de um modelo parseado.** Daria uma API mais confortável, mas reescreveria comentários e espaçamento do usuário. Editar bytes é mais simples de provar correto: o resto do arquivo não passa por código nenhum.
- **Escrever `UUID=` para partições.** É mais robusto contra a troca de nomes de device, mas exige ler o cabeçalho do swap com root para montar a prévia, e a linha mostrada deixaria de ser a que o `/proc/swaps` lista. Fica fora desta primeira versão; quem precisa de `UUID=` escreve a linha à mão e o swaptop a reconhece.
- **Remover a linha depois de apagar o arquivo**, como o resto da operação. Foi a primeira versão e tinha dois defeitos: o caminho já não resolvia para o device, e uma falha deixava a linha órfã com o arquivo já perdido.

## Consequências

- Ler a origem de boot de todos os devices custa uma leitura pequena do `/etc/fstab` por coleta, mais uma varredura de units e do zram-generator guardada por 15 segundos.
- Uma partição listada por UUID aparece como `fstab ✓` e pode ser removida com `b`, mas a linha nova de uma partição nomeia o caminho, que pode mudar em máquinas com discos removíveis.
- Um swap em disco ou arquivo ligado por outra ferramenta (`dphys-swapfile`, scripts de `rc.local`) aparece como `✗ lost` mesmo voltando sozinho, porque o swaptop só conhece as três origens acima.
- O wizard não consegue garantir que um diretório btrfs seja `nodatacow` (ver ADR 0001): lê o atributo e recusa a criação quando o diretório é copy-on-write, mas não o define.
- Os testes apontam o `LinuxBackend` para um fstab dentro de um `TempDir` (`with_fstab_path`), então nenhum teste toca o `/etc/fstab` real.
