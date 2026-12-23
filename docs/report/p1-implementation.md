# Implementasi Quick Win & Fitur P1 Devora

Tanggal: 23 Desember 2026

Dokumen ini mencatat fitur Quick Win dan P1 yang diimplementasikan setelah rilis Tahap 5 dan optimasi memori.

## 1. Export / Import Konfigurasi (Quick Win)

- Command baru: `ExportConfig { path }` dan `ImportConfig { path }`.
- Path kosong memakai default `<data-dir>/devora-config.json`.
- Export menulis preferensi `app_settings` (tanpa metadata internal first-run/platform) dan metadata proyek ke JSON.
- Import menerapkan `app_settings` dari file JSON hasil export.
- UI: Settings → **Configuration Backup** (input path opsional, tombol **Export Config** dan **Import Config**).

## 2. Local Domain & HTTPS (P1)

- Migrasi `0004_p1_features.sql` menambah tabel `project_domains`.
- Domain per proyek divalidasi ketat: hanya `*.test` (huruf kecil, angka, tanda hubung).
- Domain unik per proyek; domain yang sama tidak bisa dipakai dua proyek.
- Domain dapat diaktifkan dan dinonaktifkan secara eksplisit: tombol **Clear Domain** (atau mengosongkan input) menghapus domain proyek dan memperbarui hosts preview.
- `.devora/config.toml` menyimpan `local_domain` (portable, opsional) saat **Save .devora/config.toml**.
- Preview hosts block (`# BEGIN Devora local domains` … `# END Devora local domains`) tersedia di Settings dan dihitung dari seluruh domain proyek.
- **Apply to Hosts File…** selalu lewat dialog konfirmasi eksplisit; hanya blok bertanda Devora yang diganti, entri pengguna lain tidak disentuh. Jika OS butuh hak administrator/root, Devora menampilkan pesan kesalahan yang jelas dan tidak melakukan elevasi otomatis.
- **Generate / Refresh Certificates** membuat local CA (`devora-ca.crt`/`devora-ca.key`) dan server certificate (`server.crt`/`server.key`) di `<data-dir>/certs/` dengan SAN untuk semua domain `.test`, `localhost`, dan `127.0.0.1`.
- Trust store **tidak** diubah otomatis. Settings menampilkan path CA, perintah trust sesuai OS untuk disalin dan dijalankan manual, tombol **Copy Trust Command**, dan **Open Certificates Folder**.

## 3. Service Auto-Start (P1)

- Migrasi `0004_p1_features.sql` menambah tabel `service_autostart`.
- Opt-in per service lewat checkbox **Start automatically when Devora launches** di detail service (default nonaktif).
- Saat Devora diluncurkan, `AppCore::run_autostart()` menjalankan service yang ditandai setelah rekonsiliasi startup.
- **Autostart level OS:** checkbox **Launch Devora automatically when I sign in** di Settings → Preferences (default nonaktif) membuat entri login per-user:
  - macOS: `~/Library/LaunchAgents/dev.devora.desktop.plist`
  - Linux: `~/.config/autostart/devora.desktop`
  - Windows: registry `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `Devora`
- Tidak ada instalasi system-wide, tidak ada elevasi otomatis, dan tidak ada perubahan systemd/launchd daemon system. Service yang ditandai auto-start akan ikut berjalan saat Devora diluncurkan dari login OS.

## 4. Notifikasi Update Runtime (P1)

- Setiap runtime di snapshot membandingkan versi terpasang dengan versi terbaru di manifest yang tersedia untuk platform aktif.
- Jika ada versi lebih baru, UI Runtimes menampilkan badge **Update <versi>** dan keterangan bahwa update tidak dilakukan otomatis.
- Instalasi update tetap melalui alur **Add / Detect Runtime → Install Managed** yang sudah ada (dengan persetujuan pengguna).

## 5. Reset Settings (P1)

- Command `ResetSettings { confirmed }`; tanpa `confirmed: true` akan ditolak.
- Menghapus preferensi pengguna di `app_settings` (metadata first-run/platform dipertahankan).
- Project, service, runtime, dan seluruh file di disk tidak dihapus; runtime eksternal tidak pernah disentuh.
- UI: Settings → **Reset** dengan dialog konfirmasi yang menjelaskan dampaknya.

## 6. Runtime Java (P1)

- `RuntimeType::Java` ditambahkan ke domain, manifest `manifests/runtimes/java.toml`, dan adapter `JavaAdapter`.
- Deteksi eksternal via `java` di PATH dan lokasi umum (Homebrew, `/usr/local/bin`, `/usr/bin`).
- Validasi versi dari output `java -version` (mendukung format `openjdk version "21.0.2"` dan `java version "1.8.0_392"`).
- `resolve_env` menambahkan direktori `bin` Java ke PATH overlay dan mengisi `JAVA_HOME` bila `install_dir` terlihat seperti JDK/JRE home.
- Managed install belum ditawarkan; manifest menjelaskan dukungan deteksi lokal.

## 7. Service Memcached (P1)

- `ServiceType::Memcached` ditambahkan ke domain, manifest `manifests/services/memcached.toml`, dan adapter `MemcachedAdapter`.
- Deteksi eksternal via `memcached` di PATH dan lokasi umum; validasi versi dari `memcached -h`.
- Default port `127.0.0.1:11211`, start command `-p <port> -l 127.0.0.1 -U 0 -m 64`, stop via sinyal terminate dengan timeout 5 detik, health check TCP, dan connection URI `memcached://127.0.0.1:<port>`.
- Managed install belum ditawarkan; manifest menjelaskan dukungan deteksi lokal.

## 8. Runtime Tambahan P2 (Rust, Ruby, Bun, Deno)

- `RuntimeType::Rust`, `Ruby`, `Bun`, dan `Deno` ditambahkan ke domain, manifest masing-masing (`manifests/runtimes/{rust,ruby,bun,deno}.toml`), dan adapter terpisah.
- Deteksi eksternal read-only dari PATH, lokasi instalasi umum, serta direktori khas: `~/.cargo/bin` (rustup), `~/.rbenv/shims` dan `~/.gem/bin`, `~/.bun/bin`, `~/.deno/bin`.
- Validasi versi dari `rustc --version`, `ruby --version`, `bun --version`, dan `deno --version`.
- `resolve_env` menambahkan direktori binary ke PATH overlay; untuk Rust, `CARGO_HOME` diisi bila `install_dir` adalah `.cargo`.
- Managed install belum ditawarkan; manifest menjelaskan dukungan deteksi lokal.

## Verifikasi

- `cargo fmt --all -- --check` — lulus.
- `cargo clippy --workspace --all-targets -- -D warnings` — lulus.
- `cargo test --workspace` — seluruh test lulus (core integration 32 passed, `devora-platform` 11, `devora-runtime-manager` 20, `devora-service-manager` 23; 7 e2e ignored).
- `cargo-deny` tidak tersedia di lingkungan lokal; lisensi dependency baru (`rcgen`: MIT OR Apache-2.0) kompatibel dengan allowlist `deny.toml`.

## Catatan & Batasan

- Penulisan `/etc/hosts` dan trust store tidak melakukan elevasi otomatis; pengguna menjalankan perintah trust secara manual dan memberi konfirmasi sebelum apply hosts.
- Autostart level OS hanya membuat entri login per-user untuk meluncurkan aplikasi Devora; bukan pendaftaran service OS (launchd/systemd/Windows Service).
- Java, Rust, Ruby, Bun, Deno, dan Memcached saat ini hanya didukung lewat deteksi instalasi lokal (belum managed install).
- System Monitor (FR-DASH-04) tetap dihapus sesuai keputusan pengguna.
- Belum dilakukan pengujian visual runtime langsung untuk tata letak baru di Windows/Linux.
