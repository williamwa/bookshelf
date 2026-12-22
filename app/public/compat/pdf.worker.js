// pdf.js worker with the getOrInsert polyfill loaded first (module imports evaluate in order).
import './get-or-insert.js'
import '../foliate-js/vendor/pdfjs/pdf.worker.mjs'
