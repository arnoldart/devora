# Verifikasi redesain desktop Devora

Pengujian dilakukan pada 31 Desember 2026 di macOS pada branch \`design/devora-redesign\`. Rincian tugas dan acuan frame tersedia di [rencana implementasi](../plan/devora-desktop-redesign.md).

## Hasil

| Pemeriksaan | Hasil |
|---|---|
| Format, pemeriksaan kompilasi, build desktop, dan Clippy workspace | Lulus |
| Suite workspace | 143 lulus. Ketujuh tes integrasi bertanda ignored lulus saat dijalankan terpisah. |
| Render Slint tanpa membuka jendela native | 20 kombinasi dari lima halaman, dua tema, serta ukuran 1360 × 880 dan 960 × 640 |
| Pemilihan service | Pilihan bertahan setelah urutan model dan versi aktif berubah. Jika grup hilang, pilihan berpindah ke grup yang tersedia. Model kosong menghapus pilihan. |
| Pemetaan port | Tes memeriksa bahwa dua service dengan nama sama tetap membawa ID instance yang berbeda setelah port salah satu service diperbarui. |
| Integrasi service dan runtime lokal | Mailpit, MariaDB, Nginx, PHP, dan PostgreSQL lulus dengan direktori data sementara. Unduhan terkelola Mailpit dan Node.js juga lulus melalui rilis resmi di direktori sementara. |

Render menggunakan data contoh. Urutan gambar dari kiri ke kanan adalah Dashboard, Services, Projects, Ports, dan Settings. Baris pertama memakai tema terang, baris kedua memakai tema gelap. Lihat [lembar pratinjau](devora-redesign-preview.png).

## Selisih dan verifikasi yang tersisa

- Implementasi memakai kontrol bawaan Slint untuk input, checkbox, dan dialog sistem. Jenis huruf mengikuti font yang tersedia di platform.
- Daftar service masih memakai ikon generik. Panel versi menampilkan aksi tambahan yang tersedia pada aplikasi. Pada jendela sempit, Services dan Projects membuka detail di tempat daftar dengan tombol kembali.
- Render tanpa jendela native tidak mencakup tray, fitur aksesibilitas OS, skala DPI OS, atau izin administrator untuk file hosts. Pemeriksaan manual Windows dan Linux, perbandingan seluruh dialog dengan 20 frame, serta benchmark startup dan RAM rilis masih terbuka.
