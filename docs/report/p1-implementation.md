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
- `.devora/config.toml` menyimpan `local_domain` (portable, opsional) saat **Save .devora/config.toml**.
- Preview hosts block (`# BEGIN Devora local domains` … `# END Devora local domains`) tersedia di Settings dan dihitung dari seluruh domain proyek.
- **Apply to Hosts File…** selalu lewat dialog konfirmasi eksplisit; hanya blok bertanda Devora yang diganti, entri pengguna lain tidak disentuh. Jika OS butuh hak administrator/root, Devora menampilkan pesan kesalahan yang jelas dan tidak melakukan elevasi otomatis.
- **Generate / Refresh Certificates** membuat local CA (`devora-ca.crt`/`devora-ca.key`) dan server certificate (`server.crt`/`server.key`) di `<data-dir>/certs/` dengan SAN untuk semua domain `.test`, `localhost`, dan `127.0.0.1`.
- Trust store **tidak** diubah otomatis. Settings menampilkan path CA, perintah trust sesuai OS untuk disalin dan dijalankan manual, tombol **Copy Trust Command**, dan **Open Certificates Folder**.

## 3. Service Auto-Start (P1)

- Migrasi `0004_p1_features.sql` menambah tabel `service_autostart`.
- Opt-in per service lewat checkbox **Start automatically when Devora launches** di detail service (default nonaktif).
- Saat Devora diluncurkan, `AppCore::run_autostart()` menjalankan service yang ditandai setelah rekonsiliasi startup.
- Cakupan: auto-start saat aplikasi Devora diluncurkan (bukan registrasi layanan OS seperti launchd/systemd/Windows Services, sesuai prinsip non-invasive PRD).

## 4. Notifikasi Update Runtime (P1)

- Setiap runtime di snapshot membandingkan versi terpasang dengan versi terbaru di manifest yang tersedia untuk platform aktif.
- Jika ada versi lebih baru, UI Runtimes menampilkan badge **Update <versi>** dan keterangan bahwa update tidak dilakukan otomatis.
- Instalasi update tetap melalui alur **Add / Detect Runtime → Install Managed** yang sudah ada (dengan persetujuan pengguna).

## 5. Reset Settings (P1)

- Command `ResetSettings { confirmed }`; tanpa `confirmed: true` akan ditolak.
- Menghapus preferensi pengguna di `app_settings` (metadata first-run/platform dipertahankan).
- Project, service, runtime, dan seluruh file di disk tidak dihapus; runtime eksternal tidak pernah disentuh.
- UI: Settings → **Reset** dengan dialog konfirmasi yang menjelaskan dampaknya.

## Verifikasi

- `cargo fmt --all -- --check` — lulus.
- `cargo clippy --workspace --all-targets -- -D warnings` — lulus.
- `cargo test --workspace` — seluruh test lulus (termasuk 7 test baru di `devora-core` dan unit test `local_domain`/`manifest`).
- `cargo-deny` tidak tersedia di lingkungan lokal; lisensi dependency baru (`rcgen`: MIT OR Apache-2.0) kompatibel dengan allowlist `deny.toml`.

## Catatan & Batasan

- Penulisan `/etc/hosts` dan trust store tidak melakukan elevasi otomatis; pengguna menjalankan perintah trust secara manual dan memberi konfirmasi sebelum apply hosts.
- Auto-start hanya berlaku saat aplikasi Devora dijalankan, bukan saat boot OS.
- Belum dilakukan pengujian visual runtime langsung untuk tata letak baru di Windows/Linux.
