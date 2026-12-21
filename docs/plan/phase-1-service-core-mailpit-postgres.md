# Tahap 1 — Service Core: Mailpit & PostgreSQL *(Vertical Slice Prioritas)*

**Tujuan:** Membuat Devora langsung bermanfaat untuk kebutuhan harian pengguna dengan mengelola **Mailpit** dan **PostgreSQL** secara end-to-end: deteksi instalasi yang ada maupun *managed install*, cek konflik port sebelum start, start/stop/restart yang aman, isolasi proses milik Devora, dan tampilan log stdout/stderr di UI.

**Kenapa urutan Mailpit dulu baru PostgreSQL?**
- **Mailpit** adalah *single binary* tanpa inisialisasi data directory kompleks dan memakai 2 port (`1025` SMTP & `8025` Web UI) — ideal untuk membuktikan `process-manager`, `network-manager`, `downloader`, `archive`, dan UI Services bekerja solid terlebih dahulu.
- **PostgreSQL** kemudian ditambahkan di atas kontrak adapter yang sama dengan tambahan inisialisasi `initdb`, manajemen `pgdata`, dan *graceful shutdown* via `pg_ctl`.

---

## 1. Crate Baru pada Tahap 1

1. `crates/network-manager` — Port Inspector.
2. `crates/process-manager` — Child process supervisor, PID reconciliation, log capture.
3. `crates/downloader` — HTTPS download + progress + SHA-256 verification + staging.
4. `crates/archive` — Ekstraksi `.tar.gz` dan `.zip` yang aman dari *path traversal*.
5. `crates/service-manager` — `ServiceAdapter` trait + adapter `Mailpit` dan `PostgreSQL`.

---

## 2. Detail Implementasi Per Modul

### 1.1 Port Inspector (`crates/network-manager`)
Memenuhi `FR-NET-01`, `FR-NET-02`, dan `FR-SVC-06`:
- **Cek ketersediaan port:** uji bind TCP ke `127.0.0.1:<port>` (dan `::1` bila relevan) untuk mengetahui status `Available` vs `InUse`.
- **Inspeksi pemilik port (OS-abstracted di `platform` / `network-manager`):**
  - **macOS:** gunakan `lsof -nP -iTCP:<port> -sTCP:LISTEN -F pc` (atau API `libproc`) untuk mendapatkan PID & nama proses tanpa perlu `sudo`. Jika gagal/terbatas karena permission, kembalikan `PortOwner::Restricted`.
  - **Linux:** baca `/proc/net/tcp` + `/proc/<pid>/fd` atau fallback `ss -ltnp` (tanpa root; bila proses milik user lain, tandai `Restricted`).
  - **Windows:** Win32 `GetExtendedTcpTable` (via crate ringan atau `netstat -ano` parsing terkontrol).
- **Pre-start check API:** menerima daftar `ServicePort` dan mengembalikan daftar konflik secara eksplisit sebelum service dijalankan.
- **Tests:** unit & integration test dengan membuka `TcpListener::bind("127.0.0.1:0")` lokal untuk memverifikasi deteksi `InUse` dan pembebasan kembali menjadi `Available`.

### 1.2 Process Manager (`crates/process-manager`)
Memenuhi `FR-SVC-02`, `FR-SVC-03`, `FR-SVC-04`, `FR-SVC-05`, `FR-SVC-08`, dan Keandalan 9.2:
- **Spawning aman:**
  - Wajib gunakan `tokio::process::Command::new(&spec.executable).args(&spec.args)` — tidak pernah lewat `sh -c` atau `cmd /C`.
  - Redirect `stdout` dan `stderr` ke file log di `<logs_dir>/services/<instance_id>/stdout.log` dan `stderr.log` (atau log tergabung bertimestamp) secara streaming agar tidak memblokir pipe dan memori tetap kecil.
  - Simpan `ProcessRecord` ke SQLite dalam transaksi: `pid`, `process_start_token` (waktu mulai proses dari OS via `sysinfo`/platform API), `executable_path`, `args`, `started_at`, `status = Running`.
- **Isolasi proses (`FR-SVC-08`):**
  - Sebelum mengirim sinyal stop ke sebuah PID, verifikasi bahwa PID masih hidup **dan** `process_start_token` + nama/path executable cocok dengan catatan di SQLite.
  - Jika PID sudah dipakai proses lain, **jangan kirim sinyal**; tandai record sebagai `Stopped`/`Stale` dan catat di log.
- **Rekonsiliasi saat Startup Aplikasi:**
  - Saat Devora dibuka kembali, periksa semua `process_records` berstatus `Running`/`Starting`.
  - Jika proses Devora sebelumnya masih hidup dan valid, tampilkan status `Running` dan bisa tetap dihentikan dari Devora.
  - Jika sudah mati, perbarui status di DB menjadi `Stopped` (atau `Failed` jika tidak berhenti normal) agar tidak ada PID basi (*stale PID*).
- **Graceful Stop dengan Timeout:**
  - Mendukung strategi stop kustom dari adapter (mis. `pg_ctl stop` untuk PostgreSQL) atau sinyal graceful default (`SIGTERM` di Unix, terminate/ctrl event di Windows).
  - Tunggu hingga timeout (mis. 10 detik); jika belum berhenti, laporkan jelas dan sediakan fallback aman (force kill hanya untuk PID yang terverifikasi milik Devora).
- **Log Reader:**
  - Baca tail N baris terakhir (mis. 500 baris) + live polling/tail saat panel log dibuka, baik ketika service berjalan maupun sudah berhenti.
- **Tests:** spawn dummy child process, verifikasi PID tracking, log stdout/stderr tertulis, stop berhasil, dan uji skenario stale PID tidak mematikan proses lain.

### 1.3 Downloader & Safe Archive (`crates/downloader`, `crates/archive`)
Memenuhi Aturan Instalasi (Bagian 7.2) & Keamanan (Bagian 9.3):
- **`downloader`:**
  - Validasi skema URL wajib `https://`.
  - Stream download ke `<cache_dir>/staging/<job_id>/` sambil menghitung SHA-256 secara inkremental dan mengirim event progress (`bytes_downloaded`, `total_bytes`) serta mendukung `CancellationToken`.
  - Bandingkan SHA-256 aktual dengan checksum di manifest; jika tidak cocok → hapus file staging dan kembalikan error eksplisit.
- **`archive`:**
  - Mendukung `.tar.gz` / `.tgz` dan `.zip`.
  - Validasi setiap entry path sebelum ekstraksi: tolak absolute path, tolak `..` (`Component::ParentDir`), tolak symlink/hardlink yang keluar dari direktori tujuan (*Zip Slip / Tar Slip protection*).
  - Ekstrak ke direktori staging; setelah validasi executable lulus, lakukan atomic rename ke `<services_dir>/<service>/<version>/`.
  - Bersihkan staging jika terjadi kegagalan pada langkah mana pun.
- **Security Tests:** uji file dengan checksum salah, archive dengan entry `../../evil.txt`, dan download dibatalkan di tengah jalan.

### 1.4 Service Manager & Adapter Contract (`crates/service-manager`)
Definisikan trait `ServiceAdapter`:
- `service_type() -> ServiceType`
- `detect_external() -> Vec<DetectedService>` — mencari binary yang sudah terpasang di mesin user (read-only, tidak memindahkan/mengubah).
- `validate_binary(path) -> Result<ServiceVersion>` — jalankan `<binary> --version` / `version` dan parse versinya.
- `prepare_instance(instance, dirs) -> Result<()>` — buat config/data dir bila diperlukan (mis. `initdb` untuk PostgreSQL).
- `build_start_command(instance) -> Result<ProcessSpec>` — executable, args, env, working dir.
- `stop_strategy(instance) -> StopStrategy` — `Signal` atau `CustomCommand` (seperti `pg_ctl stop`).
- `default_ports() -> Vec<ServicePort>`
- `health_check(instance) -> HealthStatus` — opsional verifikasi port/readiness.

---

### 1.5 Adapter 1: Mailpit
- **Manifest (`manifests/services/mailpit.toml`):**
  - Sumber resmi: GitHub Releases `axllent/mailpit` (format `.tar.gz` untuk macOS/Linux, `.zip` untuk Windows; `x86_64` & `aarch64`), lengkap dengan SHA-256 per platform.
- **Deteksi Eksternal:**
  - Cek `PATH` (`mailpit`), macOS Homebrew (`/opt/homebrew/bin/mailpit`, `/usr/local/bin/mailpit`), Linux (`/usr/local/bin/mailpit`, `/usr/bin/mailpit`).
- **Konfigurasi Instance:**
  - Port default: SMTP `127.0.0.1:1025`, Web UI HTTP `127.0.0.1:8025` (keduanya dapat diubah user di UI).
  - Opsional penyimpanan database pesan Mailpit di `<data_dir>/services/mailpit/<instance_id>/mailpit.db` (flag `--database`) agar email development tersimpan rapi per instance.
- **Start Command:**
  - `mailpit --smtp 127.0.0.1:<smtp_port> --listen 127.0.0.1:<http_port> --database <db_path>`
- **Stop Strategy:** `SIGTERM` (Unix) / graceful stop (Windows) dengan timeout 5 detik.
- **Quick Action UI:** Tombol **"Open Web UI"** (`http://127.0.0.1:<http_port>`) langsung di kartu/baris Mailpit saat berstatus `Running`.

---

### 1.6 Adapter 2: PostgreSQL
- **Deteksi Eksternal (Prioritas Day-1 agar langsung bisa dipakai):**
  - **macOS:** Homebrew (`/opt/homebrew/opt/postgresql@*/bin`, `/opt/homebrew/bin`, `/usr/local/opt/postgresql@*/bin`), Postgres.app (`/Applications/Postgres.app/Contents/Versions/*/bin`), `PATH`.
  - **Linux:** `/usr/lib/postgresql/*/bin`, `PATH`.
  - **Windows:** `C:\Program Files\PostgreSQL\*\bin`, `PATH`.
  - Validasi ketersediaan 3 binary utama: `postgres`, `initdb`, `pg_ctl` (+ `psql` opsional).
- **Managed Install (`manifests/services/postgresql.toml`):**
  - Paket portable/archive terverifikasi per OS/arsitektur dengan SHA-256 (validasi sumber upstream resmi/terpercaya seperti EnterpriseDB archive atau distribusi portable resmi yang terdokumentasi per OS; jika salah satu OS belum memiliki paket portable yang bersih, nyatakan eksplisit di manifest sesuai prinsip PRD 5.1).
- **Konfigurasi & Data Directory Isolasi (Non-Invasive):**
  - Setiap managed instance PostgreSQL memiliki `data_dir` sendiri di `<data_dir>/services/postgresql/<instance_id>/pgdata` dan `socket_dir` di `<data_dir>/services/postgresql/<instance_id>/run` (Unix).
  - **Tidak pernah** menyentuh data directory PostgreSQL bawaan sistem / Homebrew / `launchd` / `systemd` kecuali user secara sadar membuat instance baru yang menunjuk ke data dir tertentu.
  - Saat pertama kali disiapkan (`prepare_instance`), jika `pgdata/PG_VERSION` belum ada:
    - Jalankan `initdb -D <pgdata> -U <superuser> --encoding=UTF8 --auth=scram-sha-256` (atau `trust` khusus lokal `127.0.0.1` dengan info transparan ke user — default lokal yang jelas dan aman).
    - Tulis file konfigurasi tambahan `devora.conf` (di-include dari `postgresql.conf`) untuk `listen_addresses = '127.0.0.1'`, `port = <port>`, `unix_socket_directories = '<socket_dir>'`.
- **Start Command:**
  - Jalankan `postgres -D <pgdata> -p <port> -k <socket_dir>` langsung sebagai child process yang diawasi `process-manager` (bukan daemonized background yang lepas kontrol), sehingga PID dan stdout/stderr langsung terpantau!
- **Stop Strategy:**
  - Prioritas 1: jalankan `pg_ctl -D <pgdata> -m fast -t 10 stop` (shutdown bersih, tidak merusak WAL/database).
  - Prioritas 2 (fallback jika `pg_ctl` gagal): kirim `SIGINT` (fast shutdown pada PostgreSQL) ke PID terverifikasi.
  - Hindari `SIGKILL` kecuali timeout habis dan user menyetujui/fallback darurat.
- **Info Koneksi di UI:**
  - Tampilkan ringkasan koneksi siap salin (`Host`, `Port`, `User`, `Data Dir`, `Connection URI` seperti `postgresql://postgres@127.0.0.1:5432/postgres`).

---

## 3. Integrasi UI (Tahap 1)

### Halaman **Services** (`views/services.slint`)
- Daftar service instance (Mailpit, PostgreSQL) menampilkan:
  - Nama, tipe, versi, sumber (`Managed` / `External`), lokasi binary & data dir.
  - Port yang digunakan + indikator konflik port.
  - Status badge (ikon + teks: `Stopped`, `Starting`, `Running`, `Stopping`, `Failed`).
  - Tombol aksi: **Start**, **Stop**, **Restart**, **Logs**, **Config/Edit Port**, **Open Web UI** (khusus Mailpit), **Remove** (hanya hapus instance/managed files dengan dialog konfirmasi yang menjelaskan dampaknya; **tidak pernah** menghapus binary eksternal atau menghapus `pgdata` tanpa persetujuan eksplisit).
- Modal/Panel **"Add / Detect Service"**:
  - Tab **Detect Installed**: scan otomatis instalasi lokal Mailpit & PostgreSQL, tampilkan hasil, lalu user pilih untuk didaftarkan.
  - Tab **Install Managed**: pilih versi dari manifest, lihat ukuran & direktori tujuan, progress bar download + cancel.
- Panel **Log Viewer**:
  - Menampilkan stdout/stderr dengan tombol Refresh, Copy, dan Open Log File.

### Halaman **Ports** (`views/ports.slint`)
- Daftar port yang dikonfigurasi oleh service Devora + fitur cek port custom (input nomor port → status Available/In Use + PID & nama proses bila diizinkan OS).
- Pesan konflik yang jelas jika port sudah dipakai (mis. *"Port 5432 sedang dipakai oleh proses `postgres` (PID 1234) — ubah port instance Devora ke 5433 atau hentikan proses tersebut"*).

### Halaman **Dashboard** (`views/dashboard.slint`)
- Tampilkan jumlah service terpasang & yang sedang berjalan (data aktual dari SQLite + `process-manager`), plus shortcut Start/Stop cepat untuk Mailpit & PostgreSQL.

---

## 4. Verifikasi & Kriteria Selesai (DoD Tahap 1)

- [ ] Mailpit dapat dideteksi dari sistem **atau** di-install secara managed (HTTPS + verifikasi SHA-256 + ekstraksi aman).
- [ ] Mailpit dapat di-Start, Web UI (`http://127.0.0.1:8025`) dapat dibuka, SMTP (`1025`) menerima email uji, log tampil di UI, dan Stop berjalan bersih.
- [ ] PostgreSQL dapat dideteksi dari instalasi lokal (dan/atau managed install), `initdb` ke `pgdata` terisolasi berjalan mulus, dapat di-Start, menerima koneksi `psql`/aplikasi, menampilkan log, dan di-Stop dengan bersih lewat `pg_ctl -m fast stop`.
- [ ] Jika port `5432` atau `1025`/`8025` sudah terpakai proses lain, Devora menolak start sebelum konflik dan memberi informasi port/proses yang jelas; user dapat mengganti port (mis. `5433`) lalu Start berhasil.
- [ ] Menekan **Stop** di Devora **tidak** menghentikan proses PostgreSQL/Mailpit lain yang bukan milik Devora.
- [ ] Jika aplikasi Devora ditutup lalu dibuka ulang, status proses direkonsiliasi dengan akurat (tidak ada stale PID palsu).
- [ ] Semua security test (checksum mismatch, zip/tar path traversal) dan integration test `process-manager` + `network-manager` lulus.
