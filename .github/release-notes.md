TUI swap/memory manager for Linux. Every binary is statically linked against musl, so it runs on any distribution, old ones included.

### Install

Pick the file for your machine (`x86_64` or `aarch64`) from the assets below.

**Debian, Ubuntu and derivatives**

```bash
curl -LO https://github.com/{{REPOSITORY}}/releases/download/{{TAG}}/swaptop-{{TAG}}-x86_64-linux.deb
sudo apt install ./swaptop-{{TAG}}-x86_64-linux.deb
```

**Fedora, RHEL, Rocky, openSUSE**

```bash
sudo dnf install https://github.com/{{REPOSITORY}}/releases/download/{{TAG}}/swaptop-{{TAG}}-x86_64-linux.rpm
```

**Any Linux (tarball)**

```bash
curl -LO https://github.com/{{REPOSITORY}}/releases/download/{{TAG}}/swaptop-{{TAG}}-x86_64-linux.tar.gz
tar xzf swaptop-{{TAG}}-x86_64-linux.tar.gz
sudo install -m 755 swaptop /usr/local/bin/
```

**From source**

```bash
cargo install --git https://github.com/{{REPOSITORY}} --tag {{TAG}}
```

Check the downloads against `SHA256SUMS.txt` with `sha256sum --check --ignore-missing SHA256SUMS.txt`.
