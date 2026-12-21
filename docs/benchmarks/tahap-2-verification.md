# Verifikasi Tahap 2 — Runtime Core & Sisa Service P0

Tanggal verifikasi: 2026-12-21

## Lingkungan

- OS: macOS 26.7.3 (Apple Silicon, aarch64)
- Runtime eksternal:
  - Node.js v26.15.0 via nvm (`~/.nvm/versions/node/v26.15.0/bin/node`)
  - PHP 8.6.1 (Homebrew, `/opt/homebrew/bin/php`, `php-cgi`, `php-fpm`)
- Service eksternal:
  - Nginx 1.31.11 (Homebrew, `/opt/homebrew/bin/nginx`)
  - MariaDB 13.1.2 (Homebrew, `/opt/homebrew/bin/mariadbd`, `mariadb-install-db`, `mariadb-admin`, `mariadb`)
- Versi managed Node.js yang diuji: `24.24.0` dan `22.24.0` (diunduh dari `nodejs.org/dist` dan diverifikasi terhadap `SHASUMS256.txt`)
- Port uji memakai port bebas yang dialokasikan dinamis (`127.0.0.1:0`) agar tidak mengganggu proses lain di mesin; tidak ada proses non-Devora yang disentuh.

## Hasil Otomatis

| Pemeriksaan | Perintah | Hasil |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Bersih |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | Bersih (termasuk peringatan Slint sudah hilang) |
| Unit & integration test | `cargo test --workspace` | **102 passed, 0 failed** (7 test e2e lokal di-*ignore* secara default) |
| E2E lokal (Tahap 1 + Tahap 2) | `cargo test -p devora-core --test e2e_local -- --ignored --nocapture --test-threads=1` | **7 passed, 0 failed** (42,66 detik) |
| Aplikasi desktop | `cargo build -p devora-desktop` lalu jalankan dengan `HOME` terisolasi | UI tampil (`UI shown elapsed_ms=937` pada build debug), first-run selesai, tanpa error runtime |

Cakupan test per crate:

- `devora-archive` (8): path traversal, absolute path, symlink keluar direktori tujuan, ekstraksi aman + mode executable.
- `devora-downloader` (6): validasi HTTPS, SHA-256 cocok, checksum mismatch membersihkan staging, pembatalan di tengah download, error stream membersihkan staging.
- `devora-network-manager` (3): deteksi port terpakai lalu bebas kembali, pesan konflik dengan pemilik proses, `check_ports`.
- `devora-platform` (8): deteksi OS, `verify_process` (alive / dead / mismatch start token), pengiriman sinyal.
- `devora-process-manager` (5): spawn + capture stdout/stderr, stop bersih, stop command kustom, stale PID tidak pernah mengirim sinyal ke proses lain, rekonsiliasi record mati/stale, tail log.
- `devora-domain` (8): tipe runtime & `ValidationStatus` (parsing roundtrip).
- `devora-database` (5): migrasi `0002_runtimes`, CRUD `runtime_installations`, aturan satu default per tipe runtime, penolakan default lintas tipe tanpa menghapus default lama, update status validasi, delete.
- `devora-runtime-manager` (12): manifest Node.js (dua versi, URL resmi, `checksums_url`, `find_checksum`, platform key), manifest PHP (Windows-only + catatan transparan), deteksi & parsing versi (`v24.24.0`, `PHP 8.4.29`, dll), pembuatan ID/metadata instalasi, `resolve_env` Node tanpa mengubah PATH proses, penolakan managed install PHP di macOS, `finalize_install` PHP (`php.ini-development` → `php.ini`) + `PHPRC`.
- `devora-service-manager` (18): manifest Mailpit/PostgreSQL/Nginx/MySQL/MariaDB, parsing versi Nginx/MySQL/MariaDB, port default Nginx `8080`, lokasi `nginx.conf`, port default MySQL/MariaDB `3306`, fallback direktori socket pendek, `reload_command` Nginx.
- `devora-core` (23): snapshot & opsi managed per platform, scan/refresh runtime, registrasi runtime eksternal (validasi, duplikat, default pertama per tipe), `SetDefaultRuntime` (validasi ulang, switch default, penolakan binary invalid), `RemoveRuntime` (wajib konfirmasi, batas penghapusan managed vs eksternal, penolakan saat service aktif memakai runtime), pesan manifest tidak tersedia (PHP Windows-only, Nginx platform, MySQL/MariaDB), `ReloadService` (id hilang, service berhenti), rekonsiliasi runtime saat startup (binary hilang → `Invalid`), serta test Tahap 1 yang sudah ada.

## E2E Lokal Tahap 2

| Test | Cakupan yang diverifikasi |
|---|---|
| `nodejs_managed_install_multi_version_env_and_removal` | Install managed `24.24.0` (HTTPS + verifikasi `SHASUMS256.txt` + ekstraksi aman + validasi versi) ke `<runtimes_dir>/nodejs/24.24.0/`; progress event; `node --version` → `v24.24.0` dan `npm --version` berjalan dengan `RuntimeEnv` tanpa mengubah `PATH` global; install `22.24.0` berdampingan tanpa merebut default; `SetDefaultRuntime` ke `22.24.0`; re-install versi yang sama → no-op; `RemoveRuntime` versi default menghapus direktori versi itu saja dan mempromosikan versi valid yang tersisa menjadi default. |
| `php_detect_register_env_and_windows_only_managed_install` | Deteksi PHP Homebrew (termasuk `available_binaries`); opsi managed PHP tidak tersedia di macOS dengan catatan platform + Windows; `InstallManagedRuntime` ditolak sebelum download; registrasi eksternal; `RuntimeEnv` prepend bin PHP tanpa `PHPRC`; `php -v` via env overlay; registrasi duplikat ditolak; remove hanya menghapus record, binary eksternal tetap ada. |
| `nginx_detect_register_start_reload_logs_and_stop` | Deteksi & registrasi Nginx eksternal; `nginx.conf` terisolasi (`daemon off;`, `listen 127.0.0.1:8080`, pid/log/temp/www di data dir instance); update port → `nginx.conf` diregenerasi saat start; Start → `Running`, PID hidup, `can_reload`, `web_ui_url`, baris port `In use by this service`; HTTP `GET /` → `200` + halaman "Devora Nginx is running"; `access.log` mencatat request, `ReadServiceLogs` mengembalikan `log_dir`; Reload via `nginx -s reload` sukses dengan PID tetap; Restart menghasilkan PID baru dan tetap melayani; Stop via `nginx -s quit` → `Stopped`, PID hilang, `nginx.pid` dihapus, port bebas. |
| `mariadb_detect_register_isolated_init_start_query_logs_and_stop` | Deteksi & registrasi MariaDB eksternal; `mariadb-install-db` menginisialisasi `data/` terisolasi; `my.cnf` berisi `datadir`, `bind-address=127.0.0.1`, `port`; update port → `my.cnf` memuat port baru saat start; Start → `Running`, PID hidup, `connection_uri`, baris port `In use by this service`; query SQL nyata via client `mariadb` (create database/table, insert, select `42`); Restart memakai datadir yang sama, data tetap ada, PID baru; `error.log` melaporkan `ready for connections`, `ReadServiceLogs` mengembalikan `log_dir`; Stop via `mariadb-admin shutdown` → `Stopped`, PID hilang, `mysqld.pid` dihapus, port bebas. |

## Kriteria Selesai (DoD Tahap 2)

| Kriteria | Status | Bukti |
|---|---|---|
| PHP & Node.js eksternal terdeteksi akurat; multi-versi managed install lulus verifikasi SHA-256 | Lulus (dengan catatan platform PHP) | E2E Node.js: deteksi eksternal via nvm/PATH dan instalasi managed dua versi (`24.24.0`, `22.24.0`) berdampingan, masing-masing diverifikasi terhadap `SHASUMS256.txt` resmi sebelum ekstraksi; `npm` ikut berfungsi. E2E PHP: deteksi Homebrew 8.6.1 beserta binary pendamping (`php`, `php-cgi`, `php-fpm`), registrasi eksternal, dan `RuntimeEnv`. **Catatan:** managed install PHP hanya ditawarkan di Windows (build resmi windows.php.net); di macOS/Linux PHP bersifat deteksi-saja dan UI/`InstallManagedRuntime` menolak dengan pesan transparan. |
| Nginx dan MySQL/MariaDB dapat Start, Stop, Restart, cek port, dan menampilkan log | Lulus (Nginx & MariaDB E2E; MySQL lewat unit test varian) | E2E Nginx dan MariaDB di atas mencakup Start, Stop, Restart, status baris port `In use by this service`, dan log. Penolakan start saat port terpakai dicakup unit test `start_refuses_port_conflict_before_spawning`. Adapter MySQL berbagi implementasi dengan MariaDB (validasi binary menolak MariaDB untuk varian MySQL, default port `3306`, init `mysqld --initialize-insecure`, stop `mysqladmin shutdown`), diuji di unit test; binary MySQL lokal tidak tersedia di mesin verifikasi sehingga E2E penuh dijalankan pada MariaDB. Managed install MySQL/MariaDB belum ditawarkan di Tahap 2 (`versions = []` + catatan di manifest). |
| Setting runtime default tidak memodifikasi PATH sistem | Lulus | `RuntimeEnv` hanya menghasilkan `path_prepend` dan variabel tambahan (mis. `PHPRC`) yang dihitung per pemakaian; E2E Node.js membuktikan `node`/`npm` berjalan dengan PATH overlay sementara sementara `std::env::var("PATH")` proses tetap identik sebelum dan sesudah, dan `SetDefaultRuntime` hanya mengubah flag default di SQLite. Tidak ada kode yang menulis PATH global OS. |

## Temuan & Perbaikan Selama Verifikasi

1. **Verifikasi identitas proses Nginx gagal saat reload di macOS.** `ps -o comm=` mengembalikan
   *process title* yang diubah Nginx (`nginx: master process ...`), bukan path executable, sehingga
   `verify_process` melaporkan mismatch dan `ReloadService` menolak. `process_executable` di
   `crates/platform/src/process.rs` kini memakai `proc_pidpath` (path executable dari kernel) dan
   menyimpan fallback `ps` untuk kasus seperti `/bin/sh` yang mengeksekusi `/bin/bash` (ditemukan oleh
   test `process-manager`). Reload, restart, dan stop Nginx kini lolos verifikasi identitas.
2. **`AppEvent::StateUpdated` melewati ambang `clippy::large_enum_variant`.** Snapshot `AppState`
   bertambah besar setelah field runtime ditambahkan; varian `StateUpdated` di-*box*
   (`Box<AppState>`) agar enum event tetap kecil dan tidak menyalin seluruh snapshot saat event di-clone.
3. **Menghapus runtime default menyisakan tanpa default.** `RemoveRuntime` kini otomatis memilih versi
   valid lain dari tipe runtime yang sama sebagai default baru bila masih ada; diuji di E2E Node.js.
4. **Peringatan Slint `padding-top` pada elemen `Text`.** Catatan kaki di `views/runtimes.slint`
   dibungkus `VerticalLayout` sehingga build UI bersih tanpa peringatan.

## Keputusan & Keterbatasan

- **Node.js managed:** multi-versi berdampingan di `<runtimes_dir>/nodejs/<versi>/`, sumber resmi
  `nodejs.org/dist/`, checksum diambil dari `SHASUMS256.txt` resmi saat install (fallback SHA-256 di
  manifest), ekstraksi aman, lalu direktori top-level arsip di-strip menjadi root instalasi.
- **PHP managed:** hanya Windows (arsip ZIP resmi `windows.php.net`), dengan `finalize_install`
  menyalin `php.ini-development` → `php.ini` dan `resolve_env` mengisi `PHPRC`. Di macOS/Linux tidak
  ada arsip portable resmi sehingga hanya deteksi eksternal; catatan ini tampil di manifest dan UI.
- **Nginx managed:** hanya Windows (ZIP resmi `nginx.org` 1.30.9); macOS/Linux melalui deteksi
  Homebrew/system/PATH. Konfigurasi selalu dibuat ulang per instance dengan `daemon off;`, worker
  tunggal, pid/log/temp di dalam data dir instance, dan port default non-privileged `8080`.
- **MySQL/MariaDB:** instance terisolasi dengan `my.cnf`, data dir, socket lokal (fallback direktori
  pendek bila path melebihi batas 103 byte macOS), inisialisasi `mysqld --initialize-insecure` atau
  `mariadb-install-db`, stop graceful `mysqladmin shutdown` / `mariadb-admin shutdown`. Managed
  install belum ditawarkan di Tahap 2; deteksi dan registrasi instalasi lokal tetap didukung.
- **Aturan uninstall managed runtime:** wajib konfirmasi eksplisit; menolak jika ada service aktif
  atau proses aktif yang executable-nya berada di dalam `install_dir`; menghapus file hanya jika
  berada di bawah `<runtimes_dir>` dan tidak dipakai record lain; binary eksternal tidak pernah dihapus.
- Screenshot UI belum diambil pada verifikasi ini; aplikasi desktop diverifikasi bisa start dan
  menampilkan window tanpa error, sementara alur fungsional diverifikasi lewat test e2e yang memakai
  `AppCore` yang sama dengan yang dipanggil UI.
- Test e2e lokal di-*ignore* secara default karena membutuhkan jaringan (download Node.js managed)
  serta binary lokal `php`, `nginx`, `mariadbd`, `mariadb-install-db`, `mariadb-admin`, `mariadb`.
