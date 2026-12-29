<h1 align="center">libsystematics</h1>
<p align="center">Linux system services for Bwliss.</p>

<p align="center">
  <a href="https://github.com/bwliss/libsystematics/blob/main/Cargo.toml">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://shieldcn.dev/badge/version-v0.1.0.svg?variant=secondary&size=sm&mode=dark&logo=git">
      <img alt="Version" src="https://shieldcn.dev/badge/version-v0.1.0.svg?variant=secondary&size=sm&mode=light&logo=git">
    </picture>
  </a>
  <a href="https://github.com/bwliss/bwliss/actions/workflows/nightly.yml">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://shieldcn.dev/github/bwliss/bwliss/ci.svg?workflow=nightly.yml&branch=main&variant=secondary&size=sm&mode=dark">
      <img alt="Nightly Releases" src="https://shieldcn.dev/github/bwliss/bwliss/ci.svg?workflow=nightly.yml&branch=main&variant=secondary&size=sm&mode=light">
    </picture>
  </a>
  <a href="LICENSE">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset="https://shieldcn.dev/badge/license-MIT.svg?variant=secondary&size=sm&mode=dark&logo=lu:scale">
      <img alt="License" src="https://shieldcn.dev/badge/license-MIT.svg?variant=secondary&size=sm&mode=light&logo=lu:scale">
    </picture>
  </a>
</p>

Systematics wraps audio, brightness, networking, Bluetooth, power, PAM, and media controls. It also handles StatusNotifier tray items.

With `libatomical` checked out next to this repo and PAM development headers installed, run `cargo test --locked`. C callers can use [systematics.h](include/systematics.h).
