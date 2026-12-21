# Tahap 2 sampai Tahap 5 — Roadmap Lanjutan MVP & Expansion

Dokumen ini merinci rencana setelah **Tahap 0 (Foundation)** dan **Tahap 1 (Service Core: Mailpit & PostgreSQL)** selesai dan tervalidasi melalui penggunaan nyata (*dogfooding*).

---

## Tahap 2 — Runtime Core & Sisa Service P0

**Tujuan:** Menyelesaikan seluruh cakupan P0 untuk Runtime Manager (**PHP** & **Node.js**) dan melengkapi sisa Service Manager P0 (**Nginx** & **MySQL/MariaDB**).

### 2.1 Database Migration (`0002_runtimes.sql`)
- Tambahkan tabel `runtime_installations`:
  - `id`, `runtime_type` (`php`, `nodejs`), `version`, `source` (`managed`/`external`), `executable_path`, `install_dir`, `os`, `arch`, `is_default`, `validation_status`, `last_validated_at`.

### 2.2 Crate `crates/runtime-manager`
- Definisikan `RuntimeAdapter` trait:
  - `detect_external()` (read-only: PATH, Homebrew, nvm/fnm/volta, Laragon/XAMPP/standard dirs).
  - `validate_executable(path)` (cek versi & integritas).
  - `resolve_env(installation)` (PATH prefix lokal & env vars yang aman, tanpa mengubah PATH global OS).
- **Adapter Node.js (`manifests/runtimes/nodejs.toml`):**
  - Sumber resmi `nodejs.org/dist/` dengan verifikasi `SHASUMS256.txt`.
  - Mendukung multi-versi berdampingan di `<runtimes_dir>/nodejs/<version>/`.
- **Adapter PHP (`manifests/runtimes/php.toml`):**
  - Strategi distribusi per OS (resmi/terverifikasi; dokumentasikan dukungan versi per OS dengan transparan).
  - Deteksi `php`, `php-cgi`, `php-fpm` (jika ada) dan `php.ini` lokal untuk managed installation.
- **Aturan Uninstall Managed Runtime (Alur 8.4 PRD):**
  - Cek apakah sedang dipakai proyek atau service aktif sebelum menghapus.
  - Hanya boleh menghapus path di dalam `<runtimes_dir>` yang tercatat sebagai `Managed`.
  - Wajib konfirmasi eksplisit.

### 2.3 Sisa Service P0 (`crates/service-manager`)
- **Adapter Nginx:**
  - Deteksi lokal & managed install.
  - Template `nginx.conf` terisolasi (pid file, temp paths, error/access logs, port default mis. `8080` agar non-privileged tanpa root!).
  - Graceful stop (`nginx -s quit`) dan reload (`nginx -s reload`).
- **Adapter MySQL / MariaDB:**
  - Deteksi lokal & managed install.
  - Inisialisasi data directory terisolasi (`mysqld --initialize-insecure` / `mariadb-install-db`), custom `my.cnf`, socket lokal, dan graceful shutdown (`mysqladmin shutdown` / `SIGTERM`).

### 2.4 UI Runtimes (`views/runtimes.slint`)
- Daftar runtime terdeteksi & managed (PHP, Node.js), indikator sumber & path, tombol Set Default, Install versi baru (dengan progress + cancel), dan Remove managed runtime.

### DoD Tahap 2
- [ ] PHP & Node.js eksternal terdeteksi akurat; multi-versi managed install lulus verifikasi SHA-256.
- [ ] Nginx dan MySQL/MariaDB dapat Start, Stop, Restart, cek port, dan menampilkan log.
- [ ] Setting runtime default tidak memodifikasi PATH sistem.

---

## Tahap 3 — Project Workflow

**Tujuan:** Menghubungkan proyek developer dengan versi runtime dan service yang dibutuhkan secara terisolasi.

### 3.1 Database Migration (`0003_projects.sql`)
- Tabel `projects` (`id`, `name`, `path`, `last_opened_at`, `created_at`).
- Tabel `project_runtimes` (`project_id`, `runtime_type`, `runtime_installation_id`).
- Tabel `project_services` (`project_id`, `service_instance_id`).

### 3.2 Crate `crates/project-manager`
- Registrasi proyek via folder picker (validasi path eksis, tidak menyalin file proyek).
- Edit display name tanpa memindahkan direktori proyek.
- Konfigurasi opsional `.devora/config.toml` di root proyek (hanya menyimpan preferensi portable seperti versi runtime/service yang dibutuhkan — bukan path absolut personal).
- **Aksi Proyek:**
  - Buka di file manager OS (`platform::open_in_file_manager`).
  - Buka di editor eksternal yang dipilih di Settings (mis. VS Code, Zed, Neovim, dll.).
  - Buka terminal eksternal pada working directory proyek dengan `PATH` ter-inject sementara ke runtime milik proyek (tanpa mengubah konfigurasi shell global).
  - Eksekusi perintah proyek dengan environment terisolasi per proyek (`FR-PRJ-06`).
- Cek dependensi proyek sebelum menghapus managed runtime.

### 3.3 UI Projects & Dashboard Update
- Halaman **Projects** (`views/projects.slint`) + detail proyek (runtime pinning, service terkait, shortcut Open Folder/Editor/Terminal).
- Halaman **Dashboard** menampilkan daftar proyek terakhir dibuka (`FR-DASH-03`).

### DoD Tahap 3
- [ ] Proyek dapat didaftarkan, dipasangkan dengan versi PHP/Node.js spesifik, dan menjalankan perintah dengan versi runtime tersebut tanpa bocor ke proyek lain.
- [ ] Buka folder, editor eksternal, dan terminal eksternal bekerja dari halaman proyek.

---

## Tahap 4 — Stabilization, Security, Performance & Release MVP

**Tujuan:** Memastikan seluruh Definition of Done MVP (Bagian 13.2 PRD) terpenuhi lintas platform.

### 4.1 CI/CD Lintas Platform (GitHub Actions)
- Matrix build & test: Windows (`windows-latest`), macOS (`macos-14` Apple Silicon + Intel target jika relevan), Linux (`ubuntu-22.04`).
- `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`.
- Validasi URL & integritas schema manifest secara berkala.

### 4.2 Audit Keamanan & Pengujian Negatif
- Test *path traversal* archive (`.zip` & `.tar.gz`).
- Test manifest invalid / korup / checksum mismatch.
- Test argumen command (tidak ada command injection dari nama proyek/path dengan spasi atau karakter khusus).
- Verifikasi tidak ada telemetry, tidak ada network call saat offline selain aksi download eksplisit oleh user.

### 4.3 Benchmark Performa & Renderer Slint
- Ukur sesuai metode Bagian 9.1 PRD di Windows, macOS, dan Linux:
  - Cold startup time (target ≤ 2 detik).
  - Idle RAM proses Devora terpisah dari child service (target ≤ 20 MB, stretch < 10 MB) pada saat startup dan setelah idle 5 menit.
  - CPU idle rata-rata selama 5 menit (target < 1%).
- Bandingkan renderer Slint (FemtoVG / Skia / Software) dan dokumentasikan trade-off di `docs/benchmarks/`.

### 4.4 Packaging, Lisensi & Distribusi
- Audit lisensi dependensi (`cargo-deny` / `cargo-about`) dan lengkapi `NOTICE` + third-party licenses di aplikasi.
- Verifikasi atribusi Slint (`AboutSlint`).
- Artefak release + SHA-256 checksum:
  - macOS: `.app` dalam `.dmg` (signing/notarization bila sertifikat tersedia).
  - Windows: native installer (MSI/NSIS/Inno Setup).
  - Linux: AppImage dan/atau `.deb` (Ubuntu 22.04+ x86_64).

---

## Tahap 5 — Expansion (P1 & P2)

Dikerjakan bertahap setelah MVP v0.1 dirilis dan mendapat masukan:
1. **System Monitor (P1):** ringkasan CPU/RAM + daftar proses dengan polling adaptif (2–5 detik atau berhenti saat tab tidak aktif).
2. **Local Domain & HTTPS (P1):** domain lokal (`.test`), preview perubahan `hosts` file sebelum elevasi/konfirmasi, dan local CA + sertifikat HTTPS development dengan persetujuan eksplisit.
3. **Service Startup & Ekspor/Impor Konfigurasi (P1):** autostart opt-in, export/import config.
4. **Runtime Tambahan (P1/P2):** Python, Go, Java, Rust toolchain, Ruby, Bun, Deno.
5. **Service Tambahan (P1/P2):** Apache, Redis, Memcached, dan service lain lewat `ServiceAdapter`.
