# Laporan Stabilisasi Tahap 4 — CI, Keamanan, Lisensi & Build Release MVP

Tanggal: 21 Desember 2026

## 1. CI/CD Lintas Platform

- [.github/workflows/ci.yml](../../.github/workflows/ci.yml):
  - `cargo fmt --all -- --check`
  - Matrix `ubuntu-22.04`, `macos-14`, `windows-latest`: `cargo clippy --workspace --all-targets -- -D warnings` dan `cargo test --workspace`.
- [.github/workflows/release.yml](../../.github/workflows/release.yml):
  - Matrix tag `v*`: build `--release --locked -p devora-desktop` untuk `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, dan `x86_64-unknown-linux-gnu`, lengkap dengan bundel `LICENSE` + `NOTICE` dan file checksum `.sha256`.

## 2. Kebijakan Lisensi & Keamanan Dependensi

- [deny.toml](../../deny.toml) ditambahkan untuk `cargo-deny`:
  - `vulnerability = "deny"`, `yanked = "deny"`, `wildcards = "deny"`, `unknown-registry = "deny"`.
  - Allowlist lisensi kompatibel Apache-2.0 termasuk `LicenseRef-Slint-Royalty-free-2.0`.
- Atribusi GUI Slint (`AboutSlint`) aktif di `crates/ui/ui/views/settings.slint`.
- `LICENSE` (Apache-2.0) dan `NOTICE` sudah tersedia di root repo.

## 3. Verifikasi Keamanan & Pengujian

| Pemeriksaan | Hasil |
|---|---|
| `cargo fmt --all -- --check` | Lulus |
| `cargo clippy --workspace --all-targets -- -D warnings` | Lulus (0 warning) |
| `devora-archive` (path traversal, absolute path, symlink escape) | **8 passed, 0 failed** |
| `devora-downloader` (HTTPS only, SHA-256 mismatch, cleanup staging, cancel) | **6 passed, 0 failed** |
| `devora-project-manager` (path validation, config portable, anti shell metacharacter, isolated PATH) | **5 passed, 0 failed** |
| `devora-database` / `devora-domain` / `devora-core` / `devora-runtime-manager` / `devora-service-manager` | Lulus pada verifikasi Tahap 3 |

## 4. Build Release & Performa

- Lingkungan: macOS (Apple Silicon, aarch64), `cargo build --release -p devora-desktop`.
- Durasi build bersih: **5m 25s**.
- Ukuran binary release: **32 MB** (`target/release/devora-desktop`).
- Referensi baseline Tahap 0 ([tahap-0-baseline.md](./tahap-0-baseline.md)):
  - Cold startup: **277 ms** (target ≤ 2 detik — lulus).
  - RAM idle: **80 MB** footprint dengan renderer femtovg / **61 MB** dengan `winit-software` (target ≤ 20 MB — masih memerlukan evaluasi lanjutan di sesi desktop/lintas OS).
  - CPU idle: **0.0%** (target < 1% — lulus).

## 5. Belum Diverifikasi Secara Lokal

- Eksekusi workflow GitHub Actions di Windows & Linux (menunggu push ke remote).
- Pengukuran RAM idle 5 menit & perbandingan renderer Skia di Windows/Linux/macOS.
- Signing/notarization `.dmg` macOS, installer Windows (MSI/NSIS), dan paket AppImage/`.deb` Linux.
