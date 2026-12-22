// pdf.js worker entry with the reader polyfills applied first (module imports evaluate in order).
import './polyfills.mjs'
import '../foliate-js/vendor/pdfjs/pdf.worker.mjs'
