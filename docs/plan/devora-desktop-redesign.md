# Rencana implementasi desain desktop Devora

**Status** Implementasi utama tersedia, sebagian verifikasi manual terbuka · **Branch** `design/devora-redesign`

**Acuan** [devora.fig](../../devora.fig), halaman **Devora 2 / Desktop**, 20 frame dalam 7 baris.

Tujuannya memudahkan pengguna memilih service, melihat status, lalu menjalankan tindakan tanpa kehilangan posisi di daftar. Pertahankan fungsi aplikasi yang sudah ada, termasuk tindakan yang tidak terlihat pada contoh desain.

## Cara mengerjakan

Kerjakan fondasi terlebih dahulu, lalu selesaikan alur Services dari memilih service hingga memeriksa hasil tindakan. Gunakan komponen itu kembali untuk Dashboard, Projects, Ports, dan Settings. Nomor frame mengikuti posisi di kanvas. Centang tugas setelah hasilnya diperiksa. Catat bukti uji dan selisih visual yang tersisa di [docs/report](../report/).

| Urutan | Frame | Hasil yang diperiksa |
|---|---|---|
| 1 | 07.1 | Komponen dan kerangka aplikasi |
| 2 | 02.1–02.5 | Daftar, detail, versi, log, dan tindakan service |
| 3 | 03.1–03.4 | Penambahan dari katalog atau instalasi lokal |
| 4 | 01.1–01.2 | Ringkasan dan akses cepat |
| 5 | 04.1–04.3 | Daftar, detail, dan pendaftaran proyek |
| 6 | 05.1–05.2 | Pemeriksaan port dan penyelesaian konflik |
| 7 | 06.1–06.3 | Preferensi, penyimpanan, domain, dan HTTPS |
| 8 | Semua | Verifikasi visual, fungsi, dan aksesibilitas |

## 1. Fondasi dan navigasi

Lokasi utama ada di [UI Slint](../../crates/ui/ui/). Periksa [penghubung Rust](../../apps/desktop/src/main.rs) saat mengubah model atau callback.

- [x] Inventarisasi aksi yang tersedia di `main_window.slint` dan petakan ke kontrol baru. Tandai aksi yang belum memiliki callback atau data pendukung.
- [ ] Catat tampilan awal, waktu startup, dan RAM idle pada build rilis sebagai pembanding di mesin yang sama.
- [ ] Turunkan warna, tipografi, jarak, radius, dan indikator fokus dari 07.1 ke `theme.slint`. Sediakan fallback font untuk Inter dan Menlo.
- [x] Terapkan tema terang dan gelap melalui `Theme.dark-mode`. Gunakan 01.2, 02.2, dan 04.2 sebagai acuan gelap untuk layar lain yang belum memiliki contoh.
- [x] Buat komponen bersama di `components/` untuk tombol, pencarian, tab, badge status, sakelar, baris daftar, dan dialog. Sertakan kondisi fokus, hover, nonaktif, dan sibuk.
- [x] Susun sidebar Dashboard, Services, Projects, Ports, dan Settings. Ambil identitas mesin dari data platform dan pertahankan kontrol jendela native tiap OS.
- [ ] Uji pada 1360 × 880 dan batas minimum 960 × 640. Saat dua panel tidak muat, tampilkan detail dengan tombol kembali yang memulihkan filter dan posisi gulir.
- [ ] Pastikan dialog mengunci fokus, Escape membatalkan bila aman, dan fokus kembali ke pemicu. Pastikan penutupan ke tray dan pembukaan kembali tetap bekerja.

## 2. Services dan runtime

Berkas utama meliputi `views/services.slint`, `models.slint`, dan `components/dialogs.slint`.

- [x] Ganti detail yang melebar di dalam baris dengan daftar di kiri dan panel detail di kanan. Tampilkan jumlah aktual, versi, port, status, dan aksi cepat.
- [x] Hubungkan pencarian serta filter All, Daemons, dan Runtimes ke `UiFilters`. Tampilkan tombol hapus filter bila hasil kosong.
- [x] Simpan pilihan dengan `group-key`. Setelah `apply_unified_services` memperbarui daftar, pertahankan pilihan yang masih terlihat atau pilih baris valid berikutnya. Kosongkan detail bila daftar kosong.
- [ ] Ambil `active-id` terbaru sebelum mengirim tindakan. Ikuti izin model seperti `can-start`, `can-stop`, dan `can-edit-ports`. Cegah pengiriman ganda saat proses berlangsung.
- [x] Hubungkan start, stop, restart, reload, force stop, salin URI, buka Web UI, dan auto-start sesuai kemampuan service.
- [x] Bedakan versi aktif service dan runtime default. Uji pergantian versi, pemasangan versi tambahan, serta pemuatan binary lokal.
- [x] Tampilkan STDOUT dan STDERR, refresh, salin log atau path, dan buka folder. Uji log kosong, baris panjang, dan perpindahan service saat log dimuat.
- [x] Buat konfirmasi force stop dan penghapusan. Biarkan opsi hapus data nonaktif secara default dan pastikan binary eksternal tetap ada setelah dilepas.
- [ ] Uji dua service dengan beberapa versi. Setelah pencarian, refresh, dan ganti versi, pastikan tindakan selalu mengenai ID yang tampil di panel.

## 3. Add Service

- [x] Bedakan kondisi belum ada service dari hasil filter kosong. Tawarkan pemindaian mesin dan penambahan service pada penggunaan pertama.
- [x] Bangun tab Download dengan kategori, pencarian, versi, indikator local only, dan aksi instalasi yang mengikuti katalog aktual.
- [x] Bangun tab Load existing dengan hasil deteksi, sumber, status sudah dimuat, pemindaian ulang, serta pemilih binary manual.
- [x] Hubungkan progres dan pembatalan ke proses instalasi. Tampilkan kesalahan dan opsi mencoba kembali tanpa kehilangan pilihan pengguna.
- [ ] Uji unduhan berhasil, gagal, dibatalkan, serta registrasi lokal berulang. Pastikan versi baru masuk ke grup yang tepat tanpa duplikasi atau perubahan PATH sistem.

## 4. Dashboard

- [x] Isi ringkasan dari `AppState`. Cocokkan jumlah service aktif, runtime, proyek, dan konflik dengan halaman masing-masing.
- [x] Hubungkan aksi cepat service, proyek terbaru, pemeriksaan port, dan tautan menuju halaman lengkap.
- [ ] Uji kondisi kosong, siap, konflik, dan gagal. Pastikan perubahan status tampil tanpa perlu membuka ulang halaman.

## 5. Projects

- [x] Buat daftar yang dapat dicari dan panel detail berbasis ID proyek. Pertahankan aksi ubah nama, lepas proyek, serta buka editor, terminal, dan folder.
- [x] Buat dialog pendaftaran dengan validasi direktori, nama opsional, penanganan duplikat, dan pesan gagal.
- [x] Hubungkan pin dan unpin runtime, link dan unlink service, simpan konfigurasi proyek, serta pengaturan domain lokal `.test`.
- [x] Jalankan perintah melalui callback proyek yang ada. Tampilkan hasil atau kegagalan dan tangani kondisi tanpa runtime.
- [ ] Uji dua proyek dengan versi berbeda. Periksa isolasi versi, direktori kerja, dan penyimpanan pilihan setelah aplikasi dibuka kembali.

## 6. Ports

- [x] Tampilkan port, pemilik, service, dan status. Bedakan port terpakai oleh service yang benar dengan konflik proses lain.
- [ ] Hubungkan refresh dan pemeriksaan port manual. Uji input kosong, nonangka, 0, 1, 65535, dan 65536.
- [x] Telusuri pemetaan `PortRow` dari snapshot ke UI. Tambahkan ID service bila diperlukan agar Edit port membuka target yang tepat. Sembunyikan aksi jika pemilik tidak dapat dipastikan.
- [x] Gunakan dialog yang sama dari Services dan Ports. Izinkan edit hanya saat service berhenti, validasi satu atau dua port, dan jelaskan bahwa perubahan berlaku saat start berikutnya.
- [ ] Simulasikan konflik pada service uji. Ubah ke port kosong, mulai ulang, lalu pastikan kedua halaman menampilkan port dan status yang konsisten.

## 7. Settings

- [x] Kelompokkan pengaturan menjadi General, Storage and backup, serta Domains and HTTPS. Pertahankan informasi versi dan lisensi.
- [ ] Hubungkan editor eksternal, close-to-tray, dan peluncuran saat login. Verifikasi nilai setelah membuka ulang aplikasi serta pemulihan tampilan jika penyimpanan gagal.
- [ ] Pertahankan aksi salin path, buka folder yang tersedia, ekspor, impor, dan reset. Uji JSON tidak valid dan pembatalan reset dengan data uji.
- [ ] Tampilkan pratinjau perubahan hosts dan permintaan konfirmasi sebelum penerapan. Uji penolakan izin tanpa mengubah konfigurasi pengguna.
- [x] Hubungkan pembuatan dan pembaruan sertifikat, buka folder, serta salin perintah trust. Pertahankan langkah trust manual.

## 8. Verifikasi dan kriteria selesai

Hasil tes macOS, pratinjau, dan batas verifikasi tercatat di [laporan verifikasi](../report/devora-desktop-redesign-verification.md).

- [x] Tambahkan tes Rust untuk pemilihan grup setelah filter atau refresh, perubahan versi aktif, dan pemetaan target edit port.
- [x] Jalankan `cargo check -p devora-desktop` setelah perubahan antarmuka Slint dan Rust.
- [x] Jalankan `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, dan `cargo test --workspace` sesuai [CI](../../.github/workflows/ci.yml).
- [ ] Jalankan `cargo run -p devora-desktop` dengan data uji. Bandingkan hasil dengan seluruh 20 frame, termasuk dialog dan tiga contoh gelap.
- [ ] Periksa navigasi keyboard, nama aksesibel tombol ikon, kontras, label status selain warna, teks panjang, dan skala layar 100%, 125%, serta 150%.
- [ ] Uji Windows, macOS, dan Linux. Pisahkan hasil CI dari pemeriksaan visual manual dan tandai platform yang belum diuji.
- [ ] Bandingkan startup dan RAM idle dengan catatan awal menggunakan metode yang sama. Selidiki regresi terhadap target di [rencana induk](README.md).
- [ ] Lampirkan hasil uji, tangkapan layar, dan perbedaan yang tersisa di laporan. Tutup pekerjaan setelah seluruh alur utama lolos dan tidak ada regresi yang menghalangi pengguna.
