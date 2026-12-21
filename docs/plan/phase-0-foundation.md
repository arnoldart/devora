# Tahap 0 — Foundation & App Shell

**Tujuan:** Membangun fondasi Cargo workspace, arsitektur batas modul, database SQLite, konfigurasi, logging, abstraksi platform, serta jendela desktop Slint yang bisa di-build dan dijalankan dengan bersih.

**Target hasil:** Aplikasi desktop Devora terbuka dengan navigasi utama, otomatis membuat direktori data + database lokal, mendeteksi OS/arsitektur, mencatat log bertimestamp, dan menampilkan halaman Settings + About (termasuk atribusi Slint).

---

## 1. Prasyarat Lingkungan

Sebelum coding, verifikasi toolchain lokal:
- Rust stable (`rustc`, `cargo`, `rustfmt`, `clippy`).
- Compiler/SDK platform untuk Slint (di macOS: Xcode Command Line Tools; di Linux: pkg-config, libxcb/wayland/fontconfig dev libs; di Windows: MSVC build tools).
- Inisialisasi Git repository + `.gitignore` standar Rust/OS.

---

## 2. Daftar Pekerjaan Detail

### 0.1 Bootstrap Workspace & Legal Files
- Buat root `Cargo.toml` bertipe `[workspace]` (`resolver = "2"`) dengan `[workspace.package]` (version `0.1.0`, edition `2021`/`2024`, license `Apache-2.0`) dan `[workspace.dependencies]` untuk menyatukan versi crate.
- Tambahkan file `LICENSE` (Apache-2.0) dan `NOTICE` (mencatat atribusi Slint Royalty-free License v2.0 & dependensi pihak ketiga).
- Tambahkan `.gitignore` (`target/`, `*.db`, `*.log`, `.DS_Store`, dll.).

### 0.2 Crate `crates/domain` (Zero External Infra Dependencies)
Buat tipe domain inti yang murni:
- `PlatformInfo`: `OsKind` (`Windows`, `MacOs`, `Linux`), `Arch` (`X86_64`, `Aarch64`), versi OS.
- `InstallSource`: `Managed`, `External`.
- `ServiceType`: `Mailpit`, `Postgresql`, `Nginx`, `Mysql`, `Mariadb`.
- `ServiceStatus`: `Stopped`, `Starting`, `Running`, `Stopping`, `Failed`, `Unknown`.
- `ServicePort`: `label` (mis. `"SMTP"`, `"Web UI"`, `"Database"`), `host`, `port`, `protocol`.
- `ServiceInstance`: identitas instance service, versi, binary path, data dir, config path, daftar port, status, log dir.
- `ProcessRecord`: PID, `process_start_token` (untuk validasi identitas proses agar tidak salah kill PID), command metadata, status, waktu start/stop, exit code.
- `DomainError`: error enum terstruktur dengan pesan yang bisa dipetakan ke pesan user-friendly di UI.
- Unit test: transisi state `ServiceStatus` yang valid/tidak valid.

### 0.3 Crate `crates/platform`
Abstraksi OS agar crate lain tidak memakai `cfg(target_os = ...)` secara tersebar:
- Deteksi `PlatformInfo` (OS & arsitektur saat runtime).
- Resolusi direktori data default standar OS (`AppDirectories`):
  - `root` (mis. `~/Library/Application Support/devora` di macOS)
  - `runtimes/`
  - `services/`
  - `data/` (lokasi SQLite & data service seperti PostgreSQL `pgdata`)
  - `logs/`
  - `cache/` (staging download & ekstraksi)
  - `config/`
- Helper buat direktori secara idempotent (`ensure_directories`).
- Helper membuka folder di file manager OS (`open` di macOS, `explorer` di Windows, `xdg-open` di Linux) untuk tombol "Open Logs Folder" / "Open Data Folder" di Settings.
- Unit test: struktur path `AppDirectories` dan pembuatan folder di temp dir.

### 0.4 Crate `crates/config`
- `AppConfig` (serialisasi TOML di `<config_dir>/devora.toml`):
  - `data_dir` override (opsional, default dari `platform`)
  - `runtimes_dir` override (opsional)
  - `log_level` (default `"info"`)
  - `port_check_before_start` (default `true`)
- Load dengan fallback aman ke default jika file belum ada, dan simpan secara atomik (tulis ke file temp lalu rename).
- Unit test: roundtrip serialize/deserialize dan fallback default.

### 0.5 Crate `crates/logging`
- Setup `tracing_subscriber` dengan output ke file log di `<logs_dir>/devora.log` (rolling daily) + stderr saat development.
- Filter level dari `AppConfig` / env `DEVORA_LOG`.
- Pastikan tidak ada logging payload sensitif.

### 0.6 Crate `crates/database` & `migrations/`
- Buat `migrations/0001_init.sql`:
  - Tabel `schema_migrations`
  - Tabel `app_settings`
  - Tabel `service_instances`
  - Tabel `process_records`
- Implementasi `Database::open(path)` dengan:
  - `PRAGMA foreign_keys = ON;`
  - `PRAGMA journal_mode = WAL;`
  - Runner migrasi berbasis transaksi (idempotent saat aplikasi dibuka ulang).
- Implementasi repository dasar:
  - `SettingsRepository` (`get`, `set`, `list_all`)
  - `ServiceRepository` (`upsert`, `list`, `find_by_id`, `update_status`, `delete`)
  - `ProcessRepository` (`insert`, `find_active`, `mark_stopped`, `find_by_owner`)
- Integration test memakai SQLite in-memory / tempfile: migrasi berulang, transaksi rollback, CRUD settings/service/process.

### 0.7 Crate `crates/core`
- Definisikan arsitektur **Command → Core → Event / State**:
  - `AppCommand`: `RefreshDashboard`, `OpenLogsFolder`, `OpenDataFolder`, `UpdateSetting`, (nanti di Tahap 1: `ScanServices`, `InstallService`, `StartService`, `StopService`, `RestartService`, `InspectPorts`, `ReadServiceLogs`).
  - `AppEvent`: `StateUpdated(...)`, `OperationProgress(...)`, `ErrorOccurred(...)`.
- `AppCore` memegang referensi ke `AppConfig`, `PlatformInfo`, `AppDirectories`, dan `Database`.
- Implementasi `FirstRun` initialization: memastikan direktori ada, migrasi DB berjalan, menyimpan metadata awal.

### 0.8 Crate `crates/ui` & `apps/desktop` (Slint Shell)
- Buat komponen Slint di `crates/ui/ui/`:
  - `theme.slint` (palet warna terang/gelap yang bersih, tipografi, spacing, status badge dengan **teks + ikon**, bukan warna saja).
  - `components/sidebar.slint` (6 menu: **Dashboard**, **Services**, **Runtimes**, **Projects**, **Ports**, **Settings**).
  - `components/status_badge.slint` (Running, Stopped, Starting, Failed, Unknown).
  - `views/dashboard.slint` (ringkasan OS/arch, jumlah service aktif, quick status).
  - `views/services.slint` (placeholder terstruktur siap diisi di Tahap 1).
  - `views/ports.slint` (placeholder siap diisi di Tahap 1).
  - `views/runtimes.slint` & `views/projects.slint` (placeholder Tahap 2 & 3 dengan keterangan jelas).
  - `views/settings.slint` (tampilkan lokasi data/logs/config, tombol buka folder log & data, info versi Devora, dan dialog/section About dengan widget **`AboutSlint`** + info lisensi Apache-2.0).
  - `main_window.slint` (layout responsif untuk ukuran desktop standar, mis. min 960×640).
- `apps/desktop/src/main.rs`:
  - Inisialisasi logging, platform, config, DB, dan Tokio runtime (di background thread).
  - Hubungkan callback UI Slint ke channel `AppCommand` dan kirim update state balik ke UI lewat `slint::invoke_from_event_loop`.

---

## 3. Verifikasi & Kriteria Selesai (DoD Tahap 0)

- [ ] `cargo check --workspace` dan `cargo clippy --workspace` lulus tanpa warning kritis.
- [ ] `cargo test --workspace` lulus (unit test `domain`, `platform`, `config`, integration test `database`).
- [ ] Aplikasi `cargo run -p devora-desktop` terbuka dengan lancar di macOS (dan siap diuji di Windows/Linux).
- [ ] Saat dijalankan pertama kali, folder data (`services`, `data`, `logs`, `cache`, `config`) dan file SQLite terbentuk otomatis.
- [ ] Log tertulis ke `<logs_dir>/devora.log`.
- [ ] Navigasi 6 halaman berfungsi, tombol "Open Logs Folder" bekerja, dan `AboutSlint` tampil di Settings.
- [ ] Pengukuran baseline awal dicatat: cold startup time & RAM idle proses Devora (RSS/footprint di macOS).
