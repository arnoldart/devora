# Product Requirements Document (PRD)
## Devora — Native Local Development Environment Manager

| Metadata | Detail |
|---|---|
| Dokumen | Product Requirements Document |
| Produk | Devora *(working title; belum melalui pemeriksaan merek dagang)* |
| Versi dokumen | 1.0.1 |
| Tanggal | 21 Desember 2026 |
| Status | Draft untuk perencanaan dan implementasi |
| Pemilik produk | Tim/maintainer Devora |
| Platform target | Windows, macOS, Linux |
| Lisensi kode Devora | Apache License 2.0 |
| GUI toolkit | Slint |

---

## 1. Ringkasan Produk

Devora adalah aplikasi desktop native untuk mengelola lingkungan pengembangan lokal pada Windows, macOS, dan Linux. Devora membantu developer mendeteksi, memasang, memilih, menjalankan, menghentikan, dan memantau runtime serta service yang dibutuhkan proyek mereka.

Devora dirancang sebagai aplikasi lokal-first: konfigurasi dan metadata disimpan di komputer pengguna, proses development berjalan secara lokal, dan aplikasi tidak membutuhkan akun, layanan cloud, atau koneksi internet untuk menjalankan runtime yang sudah terpasang. Internet hanya diperlukan ketika pengguna memilih mengunduh runtime, service, atau metadata versi.

Devora bukan IDE, bukan terminal emulator, dan bukan container manager. Devora berfokus pada pengelolaan environment agar developer dapat berpindah proyek dan versi runtime tanpa mengatur semuanya secara manual.

### 1.1 Proposisi Nilai

- **Native dan ringan:** dibangun dengan Rust dan Slint, tanpa Electron atau runtime Node.js untuk aplikasi desktop.
- **Lintas platform:** satu konsep pengelolaan environment untuk Windows, macOS, dan Linux.
- **Dua sumber runtime:** dapat mengelola runtime yang diunduh Devora maupun menggunakan instalasi yang sudah ada.
- **Project-aware:** setiap proyek dapat memilih versi runtime dan service yang dibutuhkan.
- **Transparan:** lokasi instalasi, versi, status proses, log, dan port terlihat oleh pengguna.
- **Gratis dan open-source:** tidak ada paywall atau fitur inti berbayar.

## 2. Latar Belakang dan Masalah

Developer sering mengelola beberapa proyek dengan kebutuhan versi runtime dan service yang berbeda. Misalnya, satu proyek menggunakan PHP versi tertentu dengan MySQL, sementara proyek lain membutuhkan Node.js versi berbeda dan PostgreSQL.

Pengelolaan manual dapat menimbulkan beberapa masalah:

1. Versi runtime global saling bertabrakan antarproyek.
2. Developer harus mencari, mengunduh, mengekstrak, dan mengatur PATH secara manual.
3. Service lokal berjalan di background tanpa kontrol dan visibilitas yang konsisten.
4. Konflik port sulit dilacak.
5. Cara instalasi dan pengelolaan berbeda antara Windows, macOS, dan Linux.
6. Tool yang tersedia terkadang membawa ketergantungan besar atau fitur yang tidak dibutuhkan.

Devora menyatukan tugas-tugas tersebut dalam satu aplikasi native dengan kontrol yang eksplisit dan tidak mengambil alih instalasi sistem yang sudah dimiliki pengguna.

## 3. Visi, Tujuan, dan Prinsip Produk

### 3.1 Visi

Menjadi pengelola local development environment yang ringan, transparan, dan konsisten lintas sistem operasi, tanpa mengunci developer pada layanan cloud atau ekosistem tertentu.

### 3.2 Tujuan Produk

1. Mempermudah instalasi dan pengelolaan beberapa versi runtime.
2. Memungkinkan setiap proyek menggunakan runtime yang sesuai tanpa mengubah instalasi global pengguna.
3. Menyediakan kontrol start, stop, restart, dan log untuk service development lokal.
4. Menampilkan konflik port dan status proses dengan jelas.
5. Menyimpan konfigurasi secara lokal dan dapat digunakan tanpa akun.
6. Menjaga konsumsi resource aplikasi serendah mungkin.
7. Menyediakan fondasi modular agar runtime dan service baru dapat ditambahkan tanpa mengubah keseluruhan aplikasi.

### 3.3 Prinsip Desain

- **Local-first:** data proyek, konfigurasi, dan registry disimpan lokal.
- **Non-invasive:** instalasi runtime yang sudah ada tidak dipindahkan atau dimodifikasi otomatis.
- **Explicit consent:** operasi yang mengubah atau menghapus data harus jelas dan, bila berisiko, meminta konfirmasi.
- **Least privilege:** Devora berjalan tanpa hak administrator/root secara default.
- **Predictable lifecycle:** proses yang dimulai Devora harus dapat diidentifikasi, dihentikan, dan dicatat statusnya.
- **Modular monolith:** satu aplikasi dengan modul terpisah; tidak memecah sistem menjadi microservices.
- **No artificial restriction:** fitur inti tidak dibatasi berdasarkan paket berbayar.

## 4. Target Pengguna

### Persona A — Independent Developer

Mengembangkan beberapa proyek secara bersamaan dan membutuhkan versi runtime berbeda. Mengutamakan kontrol lokal, ukuran aplikasi kecil, dan proses setup yang cepat.

### Persona B — Web Developer

Menggunakan runtime seperti PHP dan Node.js serta service seperti Nginx dan database lokal. Membutuhkan pengelolaan environment yang praktis.

### Persona C — Learner atau Student Developer

Membutuhkan cara yang mudah dipahami untuk memasang runtime dan service tanpa harus menguasai seluruh detail konfigurasi sistem operasi.

## 5. Ruang Lingkup Produk

### 5.1 Cakupan MVP

MVP berfokus pada pengelolaan runtime dan service lokal yang paling umum, project-level configuration, dan kontrol proses dasar.

| Modul | Prioritas MVP | Kapabilitas |
|---|---|---|
| Dashboard | P0 | Ringkasan runtime, service aktif, dan proyek terakhir |
| Runtime Manager | P0 | Deteksi instalasi yang ada; instalasi dan pengelolaan PHP serta Node.js |
| Service Manager | P0 | Mengelola lifecycle service PostgreSQL, Mailpit, Nginx, dan MySQL/MariaDB |
| Project Manager | P0 | Registrasi proyek, pemilihan runtime, dan konfigurasi proyek |
| Process Manager | P0 | Start, stop, restart, status, dan log proses yang dikelola Devora |
| Port Inspector | P0 | Pemeriksaan port yang digunakan dan deteksi konflik sebelum start |
| Settings | P0 | Lokasi data, direktori runtime, preferensi dasar, dan About/Licenses |
| System Monitor | P1 | Penggunaan CPU/RAM dan daftar proses dengan polling hemat resource |
| Local Domain & HTTPS | P1 | Local domain, integrasi hosts file, dan sertifikat development |
| Runtime tambahan | P1/P2 | Python, Go, Java, Rust toolchain, Ruby, Bun, dan Deno |
| Service tambahan | P1/P2 | Apache, Redis, Memcached, dan service lain melalui adapter |

**Catatan cakupan:** prioritas P0 menetapkan target produk MVP. Urutan implementasi service dapat disesuaikan setelah validasi packaging dan ketersediaan binary resmi per OS. Untuk kebutuhan *dogfooding* awal dan validasi Process Manager serta Port Inspector, **Mailpit** dan **PostgreSQL** diprioritaskan sebagai *vertical slice* service pertama sebelum Nginx, MySQL/MariaDB, dan Runtime Manager penuh. Dukungan runtime/service harus dinyatakan per versi dan sistem operasi, bukan diasumsikan identik di semua platform.

### 5.2 Di Luar Cakupan MVP

- Docker, Podman, Kubernetes, atau container orchestration.
- Remote development environment dan server management.
- Cloud sync, akun pengguna, dan dashboard berbasis web.
- Fitur AI atau integrasi model bahasa.
- IDE atau code editor bawaan.
- Terminal emulator bawaan. Devora cukup menyediakan aksi untuk membuka terminal eksternal pada direktori proyek.
- Pengelolaan package dependency proyek seperti Composer, npm, pnpm, atau pip sebagai pengganti package manager tersebut.
- Mengubah service sistem operasi yang sudah dikelola systemd, launchd, atau Windows Services secara otomatis.
- Mengubah PATH global atau konfigurasi shell tanpa persetujuan pengguna.

## 6. Platform dan Kompatibilitas

### 6.1 Target Platform Awal

| Platform | Target awal | Catatan |
|---|---|---|
| Windows | Windows 10/11 64-bit | Installer native; tidak wajib berjalan sebagai Administrator |
| macOS | macOS 12+; Apple Silicon dan Intel | Distribusi aplikasi native; signing/notarization ditangani pada proses release |
| Linux | Ubuntu LTS 22.04+ x86_64 | X11 dan Wayland; distribusi awal dapat berupa AppImage dan/atau paket `.deb` |

Versi OS dan arsitektur yang benar-benar didukung harus dicantumkan di halaman release dan diuji pada CI. Dukungan distribusi Linux selain Ubuntu LTS dapat diperluas setelah validasi dependensi sistem.

### 6.2 Prinsip Kompatibilitas

- Modul domain tidak boleh bergantung pada API khusus OS.
- Operasi filesystem, process launching, path, dan environment variable harus melalui abstraksi platform.
- Adapter runtime bertanggung jawab atas perbedaan layout binary, perintah versi, konfigurasi, dan mekanisme shutdown.
- Devora harus mendeteksi ketidakcocokan platform sebelum mengunduh atau memasang paket.

## 7. Kebutuhan Fungsional

Prioritas: **P0** = wajib untuk MVP, **P1** = rilis lanjutan, **P2** = pengembangan berikutnya.

### 7.1 Dashboard

| ID | Prioritas | Kebutuhan | Kriteria penerimaan |
|---|---|---|---|
| FR-DASH-01 | P0 | Menampilkan jumlah runtime terdeteksi dan runtime yang dikelola Devora | Angka dan daftar berasal dari registry aktual, bukan data statis |
| FR-DASH-02 | P0 | Menampilkan service yang sedang berjalan | Status diperbarui setelah lifecycle event dan saat refresh |
| FR-DASH-03 | P0 | Menampilkan proyek terakhir dibuka | Klik proyek membuka halaman detail proyek |
| FR-DASH-04 | P1 | Menampilkan ringkasan CPU/RAM | Pengambilan data tidak berjalan pada interval tinggi secara default |

### 7.2 Runtime Manager

| ID | Prioritas | Kebutuhan | Kriteria penerimaan |
|---|---|---|---|
| FR-RT-01 | P0 | Mendeteksi PHP dan Node.js yang sudah terpasang | Menampilkan versi, executable path, sumber deteksi, dan status validasi |
| FR-RT-02 | P0 | Mengunduh versi runtime yang tersedia | Pilihan versi berasal dari manifest yang terpelihara |
| FR-RT-03 | P0 | Memverifikasi checksum paket sebelum ekstraksi | Paket dengan checksum tidak cocok ditolak dan file staging dibersihkan |
| FR-RT-04 | P0 | Memasang runtime ke direktori yang dikelola Devora | Instalasi tidak menimpa instalasi eksternal dan dapat diidentifikasi di registry |
| FR-RT-05 | P0 | Mendukung beberapa versi runtime bersamaan | Versi dapat dipilih tanpa mengganti file versi lain |
| FR-RT-06 | P0 | Menentukan runtime default global | Versi default hanya memengaruhi proses yang diluncurkan Devora; PATH sistem tidak diubah diam-diam |
| FR-RT-07 | P0 | Memilih versi runtime untuk proyek | Saat menjalankan perintah proyek, executable yang dipilih proyek digunakan |
| FR-RT-08 | P0 | Menghapus runtime yang dikelola Devora | Penghapusan hanya berlaku pada direktori milik Devora dan memerlukan konfirmasi |
| FR-RT-09 | P1 | Menampilkan update versi runtime | Update tidak dilakukan otomatis tanpa persetujuan pengguna |
| FR-RT-10 | P1 | Mendukung Python, Go, dan Java | Tiap runtime menggunakan adapter dan manifest tersendiri |

**Aturan instalasi runtime:**

1. Unduh melalui HTTPS dari sumber resmi atau sumber distribusi yang telah diverifikasi maintainer.
2. Cocokkan OS, arsitektur, versi, dan format archive.
3. Verifikasi SHA-256 sebelum mengekstrak.
4. Ekstrak ke direktori staging.
5. Jalankan pemeriksaan executable dan versi.
6. Pindahkan secara atomik ke direktori final bila valid.
7. Simpan metadata instalasi ke SQLite.
8. Bersihkan staging saat instalasi gagal.

Runtime eksternal bersifat read-only dari sudut pandang Devora: aplikasi boleh mendeteksi dan menjalankannya, tetapi tidak boleh menghapus, memindah, atau memperbarui instalasi eksternal.

### 7.3 Service Manager dan Process Manager

| ID | Prioritas | Kebutuhan | Kriteria penerimaan |
|---|---|---|---|
| FR-SVC-01 | P0 | Menampilkan service yang tersedia dan statusnya | Status membedakan stopped, starting, running, stopping, failed, dan unknown |
| FR-SVC-02 | P0 | Start service | Devora mencatat PID/handle proses, executable, argumen, dan waktu start |
| FR-SVC-03 | P0 | Stop service | Mengirim shutdown/graceful signal sesuai adapter dan memiliki timeout |
| FR-SVC-04 | P0 | Restart service | Menjalankan urutan stop lalu start dan menampilkan kegagalan secara eksplisit |
| FR-SVC-05 | P0 | Melihat log stdout/stderr | Log dapat dibuka saat service berjalan dan setelah service berhenti |
| FR-SVC-06 | P0 | Mendeteksi konflik port | Sebelum start, Devora memberi tahu jika port yang dibutuhkan sedang digunakan proses lain |
| FR-SVC-07 | P0 | Menyimpan konfigurasi service | Lokasi konfigurasi dikelola dan ditampilkan kepada pengguna |
| FR-SVC-08 | P0 | Mengisolasi proses yang dijalankan Devora | Stop tidak boleh menghentikan proses lain hanya karena nama executable-nya sama |
| FR-SVC-09 | P1 | Mengatur service agar berjalan saat aplikasi/OS startup | Default nonaktif dan membutuhkan persetujuan eksplisit |
| FR-SVC-10 | P1 | Menambahkan Apache, Redis, dan Memcached | Penambahan dilakukan melalui adapter tanpa mengubah kontrak inti |

**Batas pengelolaan proses:** MVP menjalankan service sebagai child process atau proses yang secara eksplisit dibuat dan dilacak oleh Devora. MVP tidak mengambil alih Windows Services, systemd units, atau launchd daemons yang sudah ada.

### 7.4 Project Manager

| ID | Prioritas | Kebutuhan | Kriteria penerimaan |
|---|---|---|---|
| FR-PRJ-01 | P0 | Menambahkan proyek melalui pemilihan direktori | Path divalidasi dan proyek tersimpan di registry |
| FR-PRJ-02 | P0 | Mengubah nama tampilan dan lokasi proyek | Perubahan nama tidak memindahkan file proyek |
| FR-PRJ-03 | P0 | Menentukan runtime untuk proyek | Detail proyek menampilkan runtime dan versi yang dipilih |
| FR-PRJ-04 | P0 | Membuka proyek di file manager atau editor eksternal | Aksi menggunakan path proyek yang terdaftar |
| FR-PRJ-05 | P0 | Membuka terminal eksternal pada direktori proyek | Terminal memakai working directory proyek |
| FR-PRJ-06 | P0 | Menjalankan perintah proyek dengan environment terpilih | Executable runtime sesuai project setting dan environment tidak bocor ke proyek lain |
| FR-PRJ-07 | P1 | Menyimpan service dependencies per proyek | Proyek dapat mendeklarasikan service yang dibutuhkan dan statusnya |
| FR-PRJ-08 | P1 | Mengatur local domain per proyek | Perubahan hosts file harus meminta elevasi/konfirmasi yang sesuai |

File konfigurasi proyek opsional, misalnya `.devora/config.toml`, dapat digunakan untuk menyimpan preferensi yang aman dibagikan di repository. Data lokal seperti executable path absolut dan preferensi personal tetap disimpan di database pengguna.

### 7.5 Port Inspector

| ID | Prioritas | Kebutuhan | Kriteria penerimaan |
|---|---|---|---|
| FR-NET-01 | P0 | Memeriksa apakah port tersedia sebelum service start | Hasil pemeriksaan menampilkan port dan status tersedia/terpakai |
| FR-NET-02 | P0 | Menampilkan informasi proses pemakai port bila OS mengizinkan | PID/nama proses ditampilkan; jika tidak tersedia, status keterbatasan ditunjukkan |
| FR-NET-03 | P1 | Menyediakan pengaturan local domain | Pengguna dapat mengaktifkan/nonaktifkan domain lokal secara eksplisit |
| FR-NET-04 | P1 | Mengelola sertifikat HTTPS development | Sertifikat dan trust operation dijelaskan sebelum instalasi ke trust store |

### 7.6 Settings, Data, dan Help

- Pengguna dapat mengatur direktori data dan direktori runtime yang dikelola Devora.
- Pengguna dapat melihat versi Devora, versi Slint, lisensi, dan third-party notices.
- Pengguna dapat membuka direktori log dan database untuk kebutuhan troubleshooting.
- Pengaturan reset harus menjelaskan data apa yang akan dihapus dan tidak boleh menghapus runtime eksternal.
- Operasi ekspor/impor konfigurasi dapat ditambahkan pada P1.

## 8. Alur Pengguna Utama

### 8.1 First Run

1. Pengguna membuka Devora.
2. Devora membuat direktori data dan database lokal jika belum tersedia.
3. Devora mendeteksi OS dan arsitektur.
4. Devora menjalankan deteksi awal PHP dan Node.js tanpa mengubah PATH atau konfigurasi shell.
5. Dashboard menampilkan hasil deteksi dan langkah awal.
6. Pengguna dapat menambahkan runtime yang belum tersedia atau langsung mendaftarkan proyek.

### 8.2 Install Managed Runtime

1. Pengguna membuka Runtime Manager.
2. Memilih runtime, versi, OS/arsitektur yang sesuai, dan sumber paket.
3. Devora menampilkan ukuran unduhan dan direktori tujuan.
4. Pengguna memulai instalasi.
5. Devora mengunduh, memverifikasi checksum, mengekstrak ke staging, dan memvalidasi executable.
6. Devora memindahkan runtime ke direktori final dan memperbarui registry.
7. UI menampilkan status berhasil atau pesan kesalahan beserta log yang relevan.

### 8.3 Menjalankan Proyek

1. Pengguna menambahkan direktori proyek.
2. Pengguna memilih runtime dan versi untuk proyek.
3. Pengguna menentukan service yang dibutuhkan.
4. Devora memeriksa executable dan port yang diperlukan.
5. Pengguna menjalankan service atau perintah proyek.
6. Devora menampilkan status, log, dan proses yang terkait.

### 8.4 Menghapus Managed Runtime

1. Pengguna memilih runtime yang dikelola Devora.
2. Devora memeriksa apakah runtime sedang digunakan oleh proyek atau proses aktif.
3. Jika sedang digunakan, Devora menampilkan dampak dan meminta pengguna menghentikan/mengganti dependensi terlebih dahulu.
4. Pengguna mengonfirmasi penghapusan.
5. Devora menghapus hanya direktori runtime yang tercatat sebagai managed installation.
6. Registry diperbarui dan proyek yang kehilangan runtime ditandai membutuhkan tindakan.

## 9. Kebutuhan Nonfungsional

### 9.1 Performa dan Penggunaan Resource

Target berikut adalah sasaran engineering yang harus dibuktikan melalui benchmark, bukan klaim performa sebelum pengujian.

| Metrik | Target awal | Stretch goal |
|---|---|---|
| RAM idle, jendela terbuka, tidak ada service berjalan | ≤ 20 MB | < 10 MB |
| RAM saat monitoring aktif | ≤ 30 MB | — |
| CPU idle rata-rata | < 1% pada interval pengukuran 5 menit | — |
| Startup cold | ≤ 2 detik pada perangkat referensi | — |
| Polling monitor | Interval default 2–5 detik atau lebih jarang | Adaptif berdasarkan tampilan aktif |

**Metode pengukuran wajib:**

- Catat metrik OS-native yang relevan: RSS/working set/private bytes sesuai sistem operasi.
- Pisahkan RAM proses Devora dari RAM proses runtime/service eksternal.
- Ukur setelah startup dan setelah idle 5 menit.
- Uji pada Windows, macOS, dan Linux dengan skenario serta resolusi jendela yang konsisten.
- Bandingkan renderer Slint dan catat trade-off CPU, RAM, serta kompatibilitas UI.
- Jangan menyatakan target <10 MB tercapai hanya berdasarkan ukuran binary atau estimasi library.

### 9.2 Keandalan

- Kegagalan download, ekstraksi, atau validasi tidak boleh meninggalkan instalasi setengah jadi yang dianggap valid.
- Database harus menggunakan transaksi untuk perubahan registry penting.
- Status proses harus direkonsiliasi ketika aplikasi dibuka kembali; PID yang stale tidak boleh ditampilkan sebagai proses aktif.
- Operasi stop memiliki timeout dan jalur fallback yang aman.
- Error harus dapat ditelusuri melalui log bertimestamp.

### 9.3 Keamanan dan Privasi

- Tidak ada telemetry atau analytics pada MVP.
- Tidak ada akun atau upload konfigurasi ke server.
- Download paket menggunakan HTTPS dan checksum dari manifest yang dikelola.
- Validasi path untuk mencegah path traversal saat ekstraksi archive.
- Jangan membangun command shell dari string input pengguna tanpa escaping/validasi; prioritaskan process API dengan argumen terpisah.
- Jangan menjalankan operasi privileged secara default.
- Sebelum menulis hosts file atau trust store, tampilkan perubahan dan minta persetujuan.
- Jangan menyimpan secret proyek ke log.
- Database lokal berisi metadata environment, bukan pengganti secret manager.

### 9.4 Maintainability dan Extensibility

- Runtime dan service baru harus ditambahkan melalui adapter.
- Manifest versi dipisahkan dari kode UI.
- Domain model tidak bergantung pada Slint, SQLite, atau implementasi OS.
- Modul platform mengisolasi perbedaan Windows/macOS/Linux.
- Setiap adapter memiliki unit/integration tests untuk deteksi, validasi, start, stop, dan error handling.

### 9.5 Accessibility dan UX

- Status proses tidak boleh hanya dibedakan dengan warna; sertakan teks atau ikon yang jelas.
- Dialog konfirmasi harus menyebutkan tindakan dan dampaknya.
- Semua operasi panjang menampilkan progress dan dapat membatalkan operasi yang masih aman dibatalkan.
- Error message menyebutkan penyebab yang diketahui dan tindakan pemulihan yang relevan.

## 10. Arsitektur Tingkat Tinggi

### 10.1 Pendekatan

Devora menggunakan **modular monolith**: satu desktop application dan satu proses utama pada MVP, dengan batas modul internal yang jelas. Tidak ada kebutuhan microservices atau daemon terpisah pada tahap awal.

### 10.2 Stack yang Dipilih

| Area | Pilihan |
|---|---|
| Bahasa utama | Rust |
| GUI | Slint |
| Async/background work | Tokio dengan feature minimal sesuai kebutuhan |
| Penyimpanan metadata | SQLite |
| Serialisasi/config | Serde; format TOML/JSON sesuai kebutuhan |
| HTTP download | Reqwest |
| Hash/checksum | SHA-256 |
| Logging | tracing |
| System/process metrics | sysinfo dan API platform bila diperlukan |
| Archive | Library ZIP/TAR/GZip yang relevan |

Versi dependency final ditentukan saat bootstrap repository dan dikunci melalui `Cargo.lock`. Hindari mengaktifkan feature besar tanpa kebutuhan terukur.

### 10.3 Struktur Workspace yang Disarankan

```text
 devora/
 ├── apps/
 │   └── desktop/              # Entrypoint aplikasi
 ├── crates/
 │   ├── ui/                   # Slint views, UI state, bridge
 │   ├── core/                 # Use cases, commands, events, coordinator
 │   ├── domain/               # Entitas, value objects, domain errors
 │   ├── runtime-manager/      # Runtime adapters dan lifecycle
 │   ├── service-manager/      # Service adapters dan konfigurasi
 │   ├── process-manager/      # Child process supervision
 │   ├── project-manager/      # Registry dan project settings
 │   ├── network-manager/      # Port inspection, domain, certificate
 │   ├── database/             # SQLite dan repository
 │   ├── platform/             # OS abstraction
 │   ├── downloader/           # HTTP, checksum, staging
 │   ├── archive/              # Ekstraksi archive yang aman
 │   ├── config/               # App configuration
 │   └── logging/              # Logging setup dan retention
 ├── manifests/
 │   ├── runtimes/
 │   └── services/
 ├── migrations/
 ├── assets/
 ├── docs/
 ├── tests/
 ├── Cargo.toml
 ├── Cargo.lock
 ├── LICENSE
 └── NOTICE
```

### 10.4 Aturan Batas Modul

- UI tidak boleh mengakses filesystem, process, atau SQLite secara langsung.
- UI mengirim command ke application/core layer dan menerima event/state update.
- Domain tidak boleh mengimpor Slint, SQLx, atau tipe OS-specific.
- Runtime adapter berada di dalam `runtime-manager`; tidak perlu membuat crate terpisah untuk setiap runtime pada MVP.
- Semua operasi eksternal dilakukan melalui modul yang memiliki tanggung jawab jelas: platform, downloader, archive, database, dan process manager.
- Jangan memecah proses menjadi daemon sampai profiling membuktikan kebutuhan nyata.

## 11. Data dan Konfigurasi

### 11.1 Data Utama

Entitas konseptual minimum:

- `RuntimeInstallation`: runtime, versi, sumber (managed/external), executable path, OS, arsitektur, status validasi.
- `RuntimeManifest`: versi, URL paket, checksum, format archive, target OS/arsitektur, metadata executable.
- `Project`: nama tampilan, path, waktu terakhir dibuka.
- `ProjectRuntime`: project ID, runtime ID, versi yang dipilih.
- `ServiceDefinition`: jenis service, versi, default port, adapter.
- `ServiceInstance`: konfigurasi, data directory, PID/process handle, status, log location.
- `ProcessRecord`: PID, command metadata, owner module, start time, lifecycle status.
- `AppSetting`: key/value konfigurasi aplikasi.

### 11.2 Penyimpanan

- SQLite menjadi sumber data registry lokal.
- File konfigurasi runtime/service disimpan di direktori data Devora dan ditautkan dari database.
- File proyek milik pengguna tidak disalin ke direktori Devora.
- Database dapat dibangun ulang sebagian dari registry manifest dan filesystem bila terjadi kerusakan, tetapi pemulihan tidak boleh menimpa file proyek pengguna.

### 11.3 Direktori Data

Gunakan lokasi data aplikasi sesuai standar OS melalui platform abstraction. Struktur internal perlu memisahkan `runtimes`, `services`, `data`, `logs`, `cache`, dan `config`. Pengguna dapat melihat lokasi tersebut dari Settings.

## 12. UI dan Navigasi

Navigasi utama yang disarankan:

1. **Dashboard** — status ringkas dan shortcut.
2. **Runtimes** — daftar runtime, versi terdeteksi, instalasi, dan pilihan default.
3. **Services** — daftar service, kontrol lifecycle, konfigurasi, dan log.
4. **Projects** — registry proyek dan pengaturan runtime/service per proyek.
5. **Ports** — daftar port yang digunakan dan konflik.
6. **Settings** — lokasi data, preferensi, log, About, dan lisensi.

Prinsip UI:
- Hindari dashboard yang dipenuhi grafik yang terus berjalan.
- Gunakan tabel/list untuk inventory runtime dan service.
- Operasi download/install memakai progress state yang jelas.
- Detail error dan log tersedia tanpa memenuhi tampilan utama.
- Layout harus adaptif terhadap ukuran jendela desktop yang umum.

## 13. Pengujian dan Definition of Done

### 13.1 Level Pengujian

- **Unit:** parsing manifest, validasi versi, checksum, path handling, state transitions, dan domain rules.
- **Integration:** SQLite repository, downloader dengan test server, archive extraction, adapter runtime/service.
- **Platform:** process lifecycle, path resolution, environment handling, port inspection, dan packaging pada Windows/macOS/Linux.
- **UI:** navigation, loading/progress/error state, dialog konfirmasi, dan keyboard interaction dasar.
- **Security:** archive traversal, invalid manifest, corrupted download, command argument handling, dan privilege boundary.
- **Performance:** RAM/CPU/Startup benchmark pada tiap OS.

### 13.2 Definition of Done MVP

MVP dinyatakan siap untuk rilis awal ketika:

- Aplikasi dapat dibangun dan dijalankan pada Windows, macOS, dan Linux target.
- Database lokal dan konfigurasi awal dibuat dengan benar.
- PHP dan Node.js dapat dideteksi dari instalasi eksternal.
- PHP dan Node.js managed install dapat dilakukan dengan verifikasi checksum.
- Beberapa versi runtime dapat terpasang berdampingan.
- Proyek dapat dipasangkan dengan versi runtime tertentu.
- Service P0 dapat start, stop, restart, dan menampilkan log.
- Konflik port diketahui sebelum service start atau dijelaskan saat terdeteksi.
- Proses yang tidak dimiliki Devora tidak dihentikan saat pengguna menekan Stop.
- Penghapusan runtime hanya menghapus managed installation yang dipilih.
- Tidak ada telemetry, akun, cloud dependency, Docker requirement, atau paywall.
- Lisensi dan third-party notices tersedia di repository serta distribusi.
- CI menjalankan pemeriksaan build/test pada OS target yang didukung.

## 14. Tahapan Implementasi

| Tahap | Fokus | Hasil yang diharapkan |
|---|---|---|
| 0. Foundation | Cargo workspace, Slint shell, OS detection, SQLite, logging, config | Aplikasi dapat dibuka di tiga OS dan menyimpan state dasar |
| 1. Service Core (MVP Awal) | Process supervisor, service adapter, logs, port inspection, **Mailpit & PostgreSQL** | Mailpit dan PostgreSQL dapat di-install/deteksi, dijalankan, dipantau log/port-nya, dan dihentikan dengan aman |
| 2. Runtime Core & Sisa Service P0 | Manifest, detection, download, checksum, archive, PHP & Node.js, serta Nginx & MySQL/MariaDB | Runtime eksternal terdeteksi, runtime managed terpasang, dan seluruh service P0 berjalan |
| 3. Project Workflow | Project registry, project runtime pinning, external terminal/editor | Developer dapat membuka proyek dengan environment yang dipilih |
| 4. Stabilization | CI, packaging, security tests, performance profiling, docs | MVP siap dirilis sebagai versi awal |
| 5. Expansion | Runtime/service tambahan, local domain, HTTPS, monitor | Cakupan fitur berkembang berdasarkan masukan pengguna |

Urutan ini merupakan urutan dependensi teknis, bukan estimasi durasi yang dijamin. Setiap tahap harus ditutup dengan pengujian lintas platform sebelum melanjutkan ke fitur yang bergantung padanya.

## 15. Metrik Keberhasilan

### Metrik Produk

- Pengguna dapat mendaftarkan proyek baru tanpa mengubah konfigurasi global OS.
- Pengguna dapat memasang dan memilih lebih dari satu versi PHP/Node.js.
- Pengguna dapat menjalankan service P0 dan melihat log dari aplikasi.
- Pengguna dapat mengetahui sumber runtime (managed atau external) dan lokasinya.
- Tidak ada kehilangan data proyek akibat operasi install/uninstall Devora.

### Metrik Engineering

- Semua target OS yang diumumkan lolos build dan smoke test.
- Semua managed installation lulus verifikasi checksum dan executable validation.
- Tidak ada known critical/high security issue pada proses download dan archive extraction saat rilis.
- Startup, idle RAM, CPU idle, serta performa operasi utama diukur dan dicatat.
- Bug process lifecycle dan stale PID dapat direproduksi melalui test.

## 16. Risiko dan Mitigasi

| Risiko | Dampak | Mitigasi |
|---|---|---|
| Format distribusi runtime berbeda antar-OS | Adapter dan manifest menjadi kompleks | Definisikan schema manifest dan adapter per runtime/platform |
| Sumber binary tidak konsisten | Download gagal atau paket tidak valid | Gunakan sumber upstream tepercaya, checksum, dan validasi executable |
| Perbedaan process lifecycle antar-OS | Service gagal dihentikan atau status salah | Abstraksi platform dan integration test khusus OS |
| Target RAM <10 MB terlalu agresif | Optimasi mengorbankan UX atau kompatibilitas | Jadikan stretch goal dan benchmark renderer secara terpisah |
| Instalasi membutuhkan privilege | UX terganggu dan risiko keamanan meningkat | Hindari privilege secara default; minta elevasi hanya untuk aksi tertentu |
| Scope creep ke banyak runtime/service | MVP terlambat dan sulit diuji | Pertahankan prioritas P0 dan tambahkan adapter bertahap |
| Perubahan sumber download upstream | Manifest usang | Manifest versioned, CI pemeriksaan URL, dan proses update terkontrol |
| Lisensi dependency tidak sesuai | Risiko distribusi | Audit lisensi otomatis dan manual sebelum release |

## 17. Lisensi dan Distribusi

### 17.1 Lisensi Kode Devora

Kode yang ditulis khusus untuk Devora direncanakan menggunakan **Apache License 2.0**. Repository harus menyertakan file `LICENSE` dan `NOTICE`, serta copyright notice yang sesuai.

### 17.2 Lisensi Slint

Untuk distribusi desktop dengan source code Devora di bawah Apache-2.0, rencana penggunaan Slint adalah **Slint Royalty-free Desktop, Mobile, and Web Applications License v2.0**. Lisensi Slint merupakan lisensi terpisah dari lisensi kode Devora. Ketentuan atribusi harus dipenuhi, misalnya dengan menampilkan widget `AboutSlint` pada dialog About atau menggunakan badge atribusi Slint pada halaman distribusi publik.

Sebelum rilis, maintainer wajib memeriksa kembali teks lisensi resmi Slint, lisensi versi Slint yang benar-benar digunakan, serta lisensi seluruh dependency Rust dan binary runtime yang didistribusikan. Jangan menganggap lisensi Apache-2.0 Devora otomatis mencakup dependency pihak ketiga.

### 17.3 Distribusi

- Source code: repository publik.
- Windows: paket installer native.
- macOS: aplikasi `.app` dalam `.dmg` atau format distribusi setara.
- Linux: AppImage dan/atau paket distro yang dipilih untuk release awal.
- Setiap release menyertakan checksum artefak dan catatan perubahan.

## 18. Asumsi dan Keputusan yang Perlu Dijaga

| Area | Keputusan saat PRD dibuat | Catatan |
|---|---|---|
| Nama produk | Devora | Nama kerja; perlu pemeriksaan merek dan ketersediaan repository/domain |
| Bahasa | Rust | Bahasa utama seluruh logic aplikasi |
| GUI | Slint | Tidak menggunakan Electron, Tauri/WebView, atau UI web |
| Arsitektur | Modular monolith | Satu proses aplikasi pada MVP |
| Database | SQLite | Penyimpanan metadata lokal |
| Runtime | Managed + external | Dua sumber runtime harus dibedakan jelas |
| Container | Tidak termasuk | Devora tidak membutuhkan Docker |
| AI/cloud | Tidak termasuk | Tidak ada fitur AI atau cloud dependency |
| Lisensi kode | Apache-2.0 | Slint dan dependency pihak ketiga memiliki lisensinya sendiri |
| RAM | <10 MB | Stretch goal; target awal ≤20 MB idle untuk diuji |

---

## Referensi Teknis

Referensi ini digunakan untuk keputusan integrasi dan harus diperiksa kembali ketika versi dependency atau ketentuan lisensi berubah.

1. Slint — Royalty-free Desktop, Mobile, and Web Applications License v2.0: https://slint.dev/legal/royalty-free/2.0/
2. Slint — Licensing overview: https://www.slint.dev/blog/making-slint-desktop-ready
3. Slint — Legal documents and available licenses: https://www.slint.dev/legal/
4. Slint — Backends and renderers documentation: https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/
5. Slint — Winit backend and platform support: https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backend_winit/

**Akhir dokumen — Devora PRD v1.0**
