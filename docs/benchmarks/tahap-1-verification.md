# Verifikasi Tahap 1 — Service Core (Mailpit & PostgreSQL)

Tanggal verifikasi: 2026-12-21

## Lingkungan

- OS: macOS 26.7.3 (Apple Silicon, aarch64)
- Mailpit eksternal: `/opt/homebrew/bin/mailpit` v1.34.1 (Homebrew)
- PostgreSQL eksternal: `/opt/homebrew/bin/postgres` 17.12 (Homebrew), lengkap dengan `initdb`, `pg_ctl`, `psql`
- Proses non-Devora yang sudah berjalan sebelum verifikasi:
  - `postgres` (PID 5109) pada `127.0.0.1:5432` dan `[::1]:5432`
  - `mailpit` (PID 5215) pada `*:1025` dan `*:8025` (wildcard IPv6; loopback IPv4 `127.0.0.1:1025/8025` tetap bebas)
- Port uji yang dipakai Devora: Mailpit SMTP `1125` / Web UI `8125`, PostgreSQL `5433`

## Hasil Otomatis

| Pemeriksaan | Perintah | Hasil |
|---|---|---|
| Format | `cargo fmt --all -- --check` | Bersih |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | Bersih |
| Unit & integration test | `cargo test --workspace` | **70 passed, 0 failed** (3 test e2e lokal di-*ignore* secara default) |
| E2E lokal (Mailpit managed, PostgreSQL, konflik port + rekonsiliasi) | `cargo test -p devora-core --test e2e_local -- --ignored --nocapture --test-threads=1` | **3 passed, 0 failed** |
| Aplikasi desktop | `cargo build -p devora-desktop` lalu jalankan dengan `HOME` terisolasi | UI tampil (`UI shown elapsed_ms=489` pada build debug), tanpa error runtime |

Cakupan test per crate:

- `devora-archive` (8): path traversal `../../evil.txt`, absolute path, symlink keluar direktori tujuan (tar.gz & zip), ekstraksi aman + mode executable.
- `devora-downloader` (6): validasi HTTPS, SHA-256 cocok, checksum mismatch membersihkan staging, pembatalan di tengah download, error stream membersihkan staging.
- `devora-network-manager` (3): deteksi port terpakai lalu bebas kembali, pesan konflik dengan pemilik proses, `check_ports` bebas konflik.
- `devora-platform` (8): deteksi OS, `verify_process` (alive / dead / mismatch start token), pengiriman sinyal.
- `devora-process-manager` (5): spawn + capture stdout/stderr, stop bersih, stop command kustom (`pg_ctl`), stale PID tidak pernah mengirim sinyal ke proses lain, rekonsiliasi record mati/stale, tail log.
- `devora-service-manager` (11): manifest Mailpit (parse, platform, SHA-256), manifest PostgreSQL (managed install tidak tersedia), deteksi, path instance terisolasi, start command langsung, stop strategy `pg_ctl -m fast`, fallback socket dir pendek.
- `devora-core` (13): snapshot, settings, scan, cek port, edit port, penolakan start saat konflik port, remove tanpa menghapus data tanpa persetujuan.

## Kriteria Selesai (DoD Tahap 1)

| Kriteria | Status | Bukti |
|---|---|---|
| Mailpit dapat dideteksi dari sistem **atau** di-install managed (HTTPS + SHA-256 + ekstraksi aman) | Lulus | E2E `mailpit_managed_install_start_smtp_webui_logs_and_stop`: download `mailpit-darwin-arm64.tar.gz` v1.35.1, verifikasi SHA-256, ekstraksi ke staging, validasi `mailpit version --no-release-check`, rename atomik ke `<services>/mailpit/1.35.1/`. Deteksi eksternal v1.34.1 juga lulus di E2E ketiga. |
| Mailpit Start, Web UI terbuka, SMTP menerima email uji, log tampil, Stop bersih | Lulus | E2E: status `Running`, `GET /` Web UI → `HTTP/1.1 200` + konten Mailpit, email uji terkirim via SMTP `127.0.0.1:1125` dan muncul di `GET /api/v1/messages`, `ReadServiceLogs` mengembalikan output log, `Stop` → status `Stopped`, PID hilang, port `1125`/`8125` bebas kembali. |
| PostgreSQL terdeteksi, `initdb` ke `pgdata` terisolasi, Start, menerima koneksi `psql`, log tampil, Stop via `pg_ctl -m fast stop` | Lulus | E2E `postgres_detect_register_isolated_initdb_start_psql_logs_and_stop`: deteksi Homebrew 17.12, registrasi eksternal, `pgdata/PG_VERSION` dibuat `initdb`, `pgdata/devora.conf` di-include dari `postgresql.conf`, Start di port `5433`, `psql` membuat tabel + insert + select (`42`), log startup tertangkap, Stop menghapus `postmaster.pid`, PID mati, port `5433` bebas. |
| Port terpakai (mis. `5432` / `1025` / `8025`) → Devora menolak sebelum start dengan info jelas; ganti port lalu Start berhasil | Lulus | E2E: start PostgreSQL di `5432` ditolak dengan pesan `Cannot start PostgreSQL 17.12: Port 5432 (PostgreSQL on 127.0.0.1) is already in use by postgres (PID 5109) — change the instance port or stop that process`; status tetap `Stopped` dan tidak ada proses di-spawn. Setelah ganti ke `5433`, Start berhasil. Penolakan untuk port terpakai sembarang juga dicakup unit test `start_refuses_port_conflict_before_spawning`. Pada mesin ini `127.0.0.1:1025/8025` kebetulan bebas (listener FlyEnv hanya IPv6 wildcard), sehingga Mailpit tidak konflik di loopback. |
| Stop di Devora tidak menghentikan proses PostgreSQL/Mailpit lain | Lulus | Setelah Stop, `psql -h 127.0.0.1 -p 5432` tetap berhasil (diverifikasi di E2E), PID 5109 dan 5215 tetap hidup dan tetap listen di `5432`/`1025`/`8025`. `process-manager` juga punya unit test `stale_record_never_signals_unrelated_process`. |
| Tutup lalu buka ulang aplikasi → status direkonsiliasi akurat, tanpa stale PID | Lulus | E2E: service yang tetap hidup saat core/runtime ditutup muncul kembali sebagai `Running` dengan PID sama; proses yang dibunuh dari luar terdeteksi `tick()` sebagai `Failed` dan PID dibersihkan; setelah reopen tetap `Failed` tanpa PID. Rekonsiliasi record mati/stale diuji di `process-manager` (`reconcile_marks_dead_and_stale_records_without_killing`). |
| Security test & integration test `process-manager` + `network-manager` lulus | Lulus | Semua test crate terkait lulus (lihat tabel hasil otomatis). |

## Temuan & Perbaikan Selama Verifikasi

1. **Path Unix socket PostgreSQL melebihi batas 103 byte macOS.** Path
   `<data>/services/postgresql/<id>/run/.s.PGSQL.5432` (dan direktori temp test) terlalu panjang sehingga
   `postgres` gagal membuat Unix socket. Adapter kini memakai direktori `run` instance bila cukup pendek,
   dan otomatis fallback ke `<temp_dir>/devora-pg-<instance_id>` (mis. `/var/folders/.../T/devora-pg-pg-ext-xxxxxxxx`)
   bila melebihi batas. `config_path` juga diperbaiki menunjuk ke `pgdata/devora.conf` yang sebenarnya.
2. **`mailpit version` v1.35.1 memeriksa rilis GitHub.** Saat API GitHub membatasi laju (HTTP 403), perintah
   tetap mencetak versi tetapi keluar dengan status 1. Validasi binary kini memakai
   `mailpit version --no-release-check` dan mem-parse versi dari output, sehingga validasi tetap offline dan
   tidak gagal karena rate limit.
3. **Managed install PostgreSQL belum ditawarkan di Tahap 1.** Tidak ada arsip portable resmi yang bersih untuk
   semua OS/arsitektur; manifest `manifests/services/postgresql.toml` menyatakan ini eksplisit (`versions = []`
   + catatan), dan UI menampilkan "Not available" beserta alasannya. PostgreSQL tersedia lewat deteksi instalasi lokal.

## Catatan

- Screenshot UI belum diambil pada verifikasi ini; aplikasi diverifikasi bisa start dan menampilkan window
  tanpa error, sementara alur fungsional diverifikasi lewat test e2e yang memakai `AppCore` yang sama dengan
  yang dipanggil UI.
- Test e2e lokal bersifat opsional karena membutuhkan jaringan (download Mailpit managed) serta binary
  `mailpit` dan PostgreSQL lokal; test tersebut di-*ignore* secara default agar `cargo test --workspace`
  tetap portabel.
