# Optimasi dan Perapihan Kode Devora

Audit mencakup branch `feat/quick-win-p1` dengan fokus pada pembentukan snapshot, akses SQLite, dan pengiriman state ke UI desktop.

## Perubahan yang diterapkan

| Area | Perubahan | Dampak yang dapat diperiksa |
| --- | --- | --- |
| Snapshot proyek | Pin runtime dan relasi service dibaca secara batch, lalu dikelompokkan berdasarkan ID proyek. Daftar domain dipakai bersama oleh tampilan proyek dan pratinjau hosts. | Untuk `N > 0` proyek, jumlah kueri untuk bagian proyek turun dari `3N + 2` ke 4, termasuk kueri daftar proyek dan domain. Dengan 100 proyek, jumlahnya turun dari 302 ke 4. |
| Katalog runtime | Badge update menggunakan versi terbaru dari daftar paket yang sudah dibuat dalam snapshot, termasuk ketersediaan paket untuk platform aktif. | Pembacaan dan parsing ulang manifest untuk setiap runtime terdaftar dihilangkan. Katalog tetap disusun sekali per snapshot. |
| State desktop | Snapshot dibagi dengan `Arc<AppState>` antara cache jendela dan callback Slint. Mutex dilepas sebelum state diterapkan ke jendela. | Daftar proyek, runtime, service, dan port tidak lagi disalin penuh saat startup dan setiap event pembaruan state. |
| Struktur core | Pembentukan snapshot dan opsi instalasi dipindah ke modul khusus. Pembentukan tampilan proyek memiliki fungsi tersendiri. | Logika penyajian state bisa ditelusuri dari satu modul, sementara penanganan command tetap berada di `app.rs`. |

Perubahan menggunakan skema SQLite yang ada. Urutan pin, relasi service, dan domain dipertahankan melalui pengurutan kueri. Angka pada tabel berasal dari struktur kueri dan operasi yang dihapus. Dampak terhadap waktu respons dan konsumsi RAM belum diukur.

Lokasi implementasi: [snapshot](../../crates/core/src/app/snapshot.rs), [repository SQLite](../../crates/database/src/repositories.rs), dan [integrasi desktop](../../apps/desktop/src/main.rs).

## Prioritas optimasi berikutnya

| Prioritas | Temuan | Perubahan yang bisa diuji |
| --- | --- | --- |
| 1 | Perintah proyek menunggu `Command::output()` pada worker core. Perintah yang lama menunda command lain dan polling service sampai selesai. Seluruh stdout dan stderr dikumpulkan di memori. | Jalankan perintah proyek sebagai tugas yang diawasi, kirim status melalui event, dan batasi buffer output. Uji dengan perintah berdurasi panjang sambil memantau perubahan status service. |
| 2 | Snapshot memeriksa port service tanpa PID. Saat port terpakai, pencarian pemilik dapat menjalankan utilitas OS. Biaya pemeriksaan ini ikut muncul pada pembaruan state yang tidak berkaitan langsung dengan port. | Ukur durasi pemeriksaan port dan jumlah panggilan utilitas OS. Jika signifikan, gunakan hasil terakhir untuk tampilan dan perbarui saat refresh port atau saat konfigurasi maupun status service berubah. Pertahankan pemeriksaan langsung sebelum start service. |
| 3 | `apply_state` membangun kembali seluruh model Slint untuk setiap event snapshot. | Ukur waktu pembaruan UI dengan puluhan hingga ratusan entri. Jika signifikan, bandingkan daftar per bagian dan ganti hanya model yang datanya berubah. Periksa daftar yang sedang dipilih saat pembaruan tiba. |
| 4 | Instalasi runtime dan service memiliki alur serupa untuk pembatalan, progres, dan penyelesaian. | Ekstrak pengelolaan lifecycle tugas instalasi setelah alur batal, gagal, dan selesai terverifikasi. Pertahankan validasi dan registrasi masing-masing tipe di modulnya. |

Rujukan kode: [core](../../crates/core/src/app.rs), [eksekusi perintah proyek](../../crates/project-manager/src/lib.rs), [pemeriksaan port](../../crates/network-manager/src/lib.rs), dan [model desktop](../../apps/desktop/src/main.rs).

Benchmark macOS sebelumnya mencatat footprint background sekitar 31 MB pada kondisi tipikal, dengan target PRD 20 MB. Optimasi dalam laporan ini mengurangi pekerjaan saat snapshot dibuat. Pengukuran footprint idle dan close-to-tray perlu diulang sebelum menarik kesimpulan terhadap target RAM. [Benchmark memori sebelumnya](../benchmarks/memory-optimization-results.md)

## Verifikasi

Tes regresi mencakup beberapa proyek dengan kombinasi pin runtime, relasi service, dan domain yang berbeda, termasuk proyek kosong. Tes juga memeriksa urutan relasi, urutan domain pada pratinjau hosts, dan badge update untuk runtime dengan serta tanpa paket terkelola di macOS arm64. [Tes regresi](../../crates/core/tests/core_tests.rs)

- `cargo fmt --all -- --check` lulus.
- `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` lulus.
- `cargo test --workspace --locked --offline --quiet --no-fail-fast` lulus dengan 140 tes berhasil. Tujuh tes end-to-end dilewati sesuai konfigurasi karena memerlukan instalasi lokal atau unduhan.
- `git diff --check` lulus.
