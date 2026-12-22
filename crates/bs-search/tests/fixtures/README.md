# bs-search test fixtures

- `nlc-ocr-p39.txt` — PDFium text layer (OCR) of page 39 of `nlc-jingdian-shiwen-v9-text.pdf`
  (經典釋文 第9冊, Qing woodblock edition, National Library of China via Internet Archive
  item `nlc-892-cbm0444-368562`; public domain, IA licenseurl publicdomain/mark/1.0; see
  tools/corpus/manifest.toml id `ia-nlc-jingdian-pdf`). The OCR is noisy, which is the point: it
  shows the space-between-every-character layout that `text::normalize_cjk_spacing` fixes.
