# 0002. Salvar os ajustes da aba Tuning num arquivo próprio do sysctl.d

## Status

Aceito

## Contexto

A aba Tuning aplica valores em `/proc/sys` e precisa deixá-los persistidos no boot. Segundo `sysctl.d(5)`, o `systemd-sysctl` lê `/etc/sysctl.d`, `/run/sysctl.d`, `/usr/local/lib/sysctl.d` e `/usr/lib/sysctl.d` e aplica os arquivos em ordem alfabética do nome, sem ler `/etc/sysctl.conf` (em Debian e Ubuntu um link `99-sysctl.conf` o põe no diretório). O swaptop roda como root em `/etc`, então um arquivo corrompido na metade da escrita ou a edição de um arquivo que pertence ao usuário ou à distribuição são riscos reais.

## Decisão

- O `s` escreve **só** `/etc/sysctl.d/90-swaptop.conf`. Nenhum outro arquivo é lido para escrita ou alterado.
- A escrita é atômica: arquivo temporário no mesmo diretório, `fsync` do arquivo, `rename` sobre o destino e `fsync` do diretório. O conteúdo existente do arquivo é preservado e só a linha da chave muda.
- O nome `90-swaptop.conf` perde para qualquer arquivo que venha depois na ordem alfabética (`99-*.conf`, inclusive o link `99-sysctl.conf`). Em vez de escolher um nome que sempre ganhe, o swaptop relê a coluna Persisted depois de salvar e avisa na barra de status quando outro arquivo, com valor diferente, ganha no boot.
- Os parâmetros do zswap não passam pelo `sysctl.d`, porque o `systemd-sysctl` só aplica `/proc/sys`. Eles ficam somente leitura e a coluna Persisted aponta a linha de comando do kernel.

## Consequências

- Um crash no meio do `s` deixa o arquivo antigo ou o novo, nunca um arquivo pela metade.
- O usuário continua dono dos seus próprios arquivos: o swaptop não edita `99-zram.conf` nem outros arquivos de `sysctl.d`, mesmo quando eles vencem. O custo é que, nesse caso, o usuário precisa editar o outro arquivo.
- O desfazer da sessão (`u`) não mexe em arquivos: restaura só o `/proc/sys`.
- Os testes apontam todos os caminhos (`/proc/sys`, zswap, `sysctl.d`, `cmdline`) para um diretório temporário, então nenhum teste toca no sistema real.
