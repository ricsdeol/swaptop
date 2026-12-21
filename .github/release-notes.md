TUI swap/memory manager for Linux. Every binary is statically linked against musl, so it runs on any distribution, old ones included.

### Install

Every asset exists for `x86_64` and `aarch64`. The commands below pick the one for your machine with `uname -m`.

**Install script** (any Linux, picks the architecture, checks the checksum, installs to `/usr/local/bin`)

```bash
curl -fsSL https://raw.githubusercontent.com/{{REPOSITORY}}/main/install.sh | SWAPTOP_VERSION={{TAG}} sh
```

**Debian, Ubuntu and derivatives**

```bash
curl -LO https://github.com/{{REPOSITORY}}/releases/download/{{TAG}}/swaptop-{{TAG}}-$(uname -m)-linux.deb
sudo apt install ./swaptop-{{TAG}}-$(uname -m)-linux.deb
```

**Fedora, RHEL, Rocky, openSUSE**

```bash
sudo dnf install https://github.com/{{REPOSITORY}}/releases/download/{{TAG}}/swaptop-{{TAG}}-$(uname -m)-linux.rpm
```

**Any Linux (tarball)**

```bash
curl -LO https://github.com/{{REPOSITORY}}/releases/download/{{TAG}}/swaptop-{{TAG}}-$(uname -m)-linux.tar.gz
tar xzf swaptop-{{TAG}}-$(uname -m)-linux.tar.gz
sudo install -m 755 swaptop /usr/local/bin/
```

**From source**

```bash
cargo install --git https://github.com/{{REPOSITORY}} --tag {{TAG}}
```

Check the downloads against `SHA256SUMS.txt` with `sha256sum --check --ignore-missing SHA256SUMS.txt`.
