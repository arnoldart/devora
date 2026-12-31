# Devora — Master Implementation Plan

Dokumen ini adalah rencana implementasi teknis untuk **Devora** berdasarkan [Devora_PRD_v1.0.md](../../Devora_PRD_v1.0.md) (v1.0.1).

Rencana ini menggunakan pendekatan **vertical slice** agar kebutuhan mendesak pengguna (**PostgreSQL + Mailpit**) dapat langsung digunakan (*dogfooding*) sedini mungkin setelah fondasi aplikasi selesai, tanpa menyimpang dari arsitektur modular monolith di PRD.

**Redesain desktop** — [Rencana implementasi dan checklist per fitur](./devora-desktop-redesign.md) untuk halaman Devora 2 / Desktop di [devora.fig](../../devora.fig).

---

## 1. Ringkasan Strategi & Urutan Tahapan

| Tahap | Fokus Utama | Deliverable Nyata | Dokumen Detail |
|---|---|---|---|
| **Tahap 0** | Foundation & App Shell | Workspace Cargo, UI shell Slint (6 menu navigasi), OS/path abstraction, SQLite + migrations, config, logging | [phase-0-foundation.md](./phase-0-foundation.md) |
| **Tahap 1** | **Service Core: Mailpit & PostgreSQL** *(Prioritas Mendesak)* | Deteksi & managed install Mailpit + PostgreSQL, Process Supervisor, Port Inspector, Log viewer, kontrol Start/Stop/Restart dari UI | [phase-1-service-core-mailpit-postgres.md](./phase-1-service-core-mailpit-postgres.md) |
| **Tahap 2** | Runtime Core & Sisa Service P0 | Deteksi & managed install PHP & Node.js (multi-versi), adapter Nginx & MySQL/MariaDB | [phase-2-to-5-roadmap.md](./phase-2-to-5-roadmap.md#tahap-2--runtime-core--sisa-service-p0) |
| **Tahap 3** | Project Workflow | Project registry, runtime pinning (`.devora/config.toml`), open editor/terminal eksternal, run command terisolasi | [phase-2-to-5-roadmap.md](./phase-2-to-5-roadmap.md#tahap-3--project-workflow) |
| **Tahap 4** | Stabilization & Release MVP | CI lintas OS, security tests, benchmark RAM/CPU/startup, packaging (`.dmg`, installer Windows, AppImage/`.deb`), audit lisensi | [phase-2-to-5-roadmap.md](./phase-2-to-5-roadmap.md#tahap-4--stabilization--release-mvp) |
| **Tahap 5** | Expansion (P1/P2) | Local domain & HTTPS, System Monitor adaptif, runtime tambahan (Python/Go/Java/dll), service tambahan (Redis/Apache/Memcached) | [phase-2-to-5-roadmap.md](./phase-2-to-5-roadmap.md#tahap-5--expansion-p1p2) |

---

## 2. Keputusan Teknis Kunci

Keputusan berikut menjaga target **RAM idle ≤ 20 MB** (*stretch* < 10 MB), **startup ≤ 2 detik**, lintas platform (macOS, Windows, Linux), dan aturan batas modul PRD:

| Area | Pilihan Teknis | Alasan |
|---|---|---|
| Bahasa & GUI | Rust + Slint (`1.x`) | Native, ringan, tanpa Electron/WebView. Atribusi via widget `AboutSlint` sesuai Slint Royalty-free License v2.0. |
| Async Runtime | `tokio` (feature minimal: `rt-multi-thread`, `process`, `time`, `sync`, `fs`, `io-util`) | Menghindari bloat dependensi dan menjaga RAM tetap rendah. |
| Database | `rusqlite` (bundled SQLite) + file SQL di `migrations/` | Jauh lebih ringan dibanding async ORM/pool berat; cocok untuk desktop lokal single-user dengan transaksi eksplisit. |
| HTTP & Hash | `reqwest` (`rustls-tls`, `stream`) + `sha2` | Tidak bergantung pada OpenSSL sistem; mendukung streaming progress & verifikasi SHA-256. |
| Archive | `zip` + `flate2` + `tar` | Ekstraksi aman lintas OS dengan validasi ketat anti *path traversal*. |
| Logging | `tracing` + `tracing-subscriber` + `tracing-appender` | Log terstruktur bertimestamp dengan rotasi harian dan bebas dari data sensitif/secret. |
| Config & Serialisasi | `serde`, `toml`, `serde_json` | Konfigurasi aplikasi, manifest versi, dan `.devora/config.toml`. |
| Platform Paths | `directories` (dibungkus di crate `platform`) | Menggunakan lokasi data standar OS (macOS `~/Library/Application Support/devora`, Linux XDG, Windows `%LOCALAPPDATA%\devora`). |

---

## 3. Arsitektur Workspace & Batas Modul

Struktur workspace mengikuti Bagian 10.3 PRD. Crate ditambahkan bertahap sesuai fase agar kompilasi awal tetap cepat dan bersih:

```text
devora/
├── apps/
│   └── desktop/              # Entrypoint binary, wiring dependency, event loop Slint + Tokio
├── crates/
│   ├── domain/               # [Tahap 0] Entitas murni, value objects, state machine, domain errors
│   ├── platform/             # [Tahap 0] Abstraksi OS, arch, direktori data, sinyal proses, port OS API
│   ├── config/               # [Tahap 0] Konfigurasi aplikasi & direktori kerja
│   ├── logging/              # [Tahap 0] Setup tracing & retensi log
│   ├── database/             # [Tahap 0] SQLite connection, migrations, repositories
│   ├── core/                 # [Tahap 0] Use cases, command handler, event bus, app state coordinator
│   ├── ui/                   # [Tahap 0] Komponen & halaman Slint + UI bridge
│   ├── process-manager/      # [Tahap 1] Child process supervision, PID tracking, log capture
│   ├── network-manager/      # [Tahap 1] Port Inspector (cek port + deteksi proses pemakai)
│   ├── downloader/           # [Tahap 1] HTTPS download, progress, SHA-256 verification, staging
│   ├── archive/              # [Tahap 1] Ekstraksi ZIP/TAR.GZ aman (anti path traversal)
│   ├── service-manager/      # [Tahap 1] ServiceAdapter trait + Mailpit, PostgreSQL (+ Nginx, MySQL di Tahap 2)
│   ├── runtime-manager/      # [Tahap 2] RuntimeAdapter trait + PHP, Node.js
│   └── project-manager/      # [Tahap 3] Project registry, .devora/config.toml, external editor/terminal
├── manifests/
│   ├── services/             # Manifest versi & checksum service (mailpit.toml, postgresql.toml, ...)
│   └── runtimes/             # Manifest versi & checksum runtime (php.toml, nodejs.toml, ...)
├── migrations/               # File SQL migrasi SQLite berurutan (0001_init.sql, ...)
├── assets/                   # Ikon aplikasi & aset UI
├── docs/
│   └── plan/                 # Dokumen rencana implementasi ini
├── LICENSE                   # Apache License 2.0
└── NOTICE                    # Atribusi & third-party notices
```

### Aturan Ketergantungan (Wajib Dijaga)

1. **`domain` tidak boleh mengimpor** `slint`, `rusqlite`, `tokio`, `reqwest`, atau API khusus OS.
2. **`ui` tidak boleh mengakses** filesystem, SQLite, atau proses OS secara langsung — semua aksi lewat *command* ke `core`, dan UI diperbarui lewat *event/state snapshot*.
3. **Adapter tidak dibuat crate terpisah per tool** — Mailpit, PostgreSQL, Nginx, MySQL berada di dalam `crates/service-manager/src/adapters/`.
4. **Tidak ada shell string injection** — semua eksekusi binary wajib pakai `Command::new(path).args([...])`.
5. **Non-invasive & Least Privilege** — tidak menyentuh `systemd`/`launchd`/Windows Services, tidak mengubah `PATH` global, tidak menghapus binary eksternal.

---

## 4. Model Data Awal (SQLite Schema Overview)

Skema inti yang disiapkan sejak Tahap 0 & digunakan penuh mulai Tahap 1:

- `app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL)`
- `service_instances (id TEXT PRIMARY KEY, service_type TEXT NOT NULL, name TEXT NOT NULL, source TEXT NOT NULL, version TEXT NOT NULL, binary_path TEXT NOT NULL, config_path TEXT, data_dir TEXT, ports_json TEXT NOT NULL, status TEXT NOT NULL, log_dir TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)`
- `process_records (id TEXT PRIMARY KEY, owner_type TEXT NOT NULL, owner_id TEXT NOT NULL, pid INTEGER NOT NULL, process_start_token TEXT, executable_path TEXT NOT NULL, args_json TEXT NOT NULL, status TEXT NOT NULL, started_at TEXT NOT NULL, stopped_at TEXT, exit_code INTEGER)`
- *(Tahap 2)* `runtime_installations`
- *(Tahap 3)* `projects`, `project_runtimes`, `project_services`

---

## 5. Cara Eksekusi Plan Ini

1. Review dokumen di folder `docs/plan/` ini.
2. Jika sudah sesuai, mulai eksekusi dari **[Tahap 0: Foundation](./phase-0-foundation.md)**.
3. Lanjut langsung ke **[Tahap 1: Service Core — Mailpit & PostgreSQL](./phase-1-service-core-mailpit-postgres.md)** hingga kamu bisa menyalakan, memantau log, mengecek port, dan menghentikan PostgreSQL + Mailpit dari aplikasi Devora.
4. Evaluasi hasil *dogfooding* Tahap 1 sebelum masuk ke Tahap 2.
