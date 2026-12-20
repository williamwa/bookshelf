# Validate a generated library with the real Calibre (run via calibre-debug):
#   /Applications/calibre.app/Contents/MacOS/calibre-debug tools/synth-library/calibre_check.py -- [--check] <library>
# calibredb refuses to run while the Calibre GUI is open, calibre-debug does not.
import sys, time
from calibre.library import db
from calibre.library.check_library import CheckLibrary
p = sys.argv[-1]
t=time.time(); d = db(p).new_api; print('open_s', round(time.time()-t,2))
ids = d.all_book_ids(); print('books', len(ids))
mi = d.get_metadata(next(iter(ids))); print('first', mi.title, mi.authors, mi.series, mi.tags, mi.languages, mi.identifiers)
print('formats sample', d.formats(5), d.format_abspath(5, d.formats(5)[0]) if d.formats(5) else None)
print('custom', [(k, d.field_for(k, 7)) for k in ('#read','#myenum','#genre','#myseries')])
print('saved searches', list(d.pref('saved_searches').keys()))
print('annotations', len(d.all_annotations()))
print('search zho', len(d.search('languages:zho')), 'search tag', len(d.search('tag:Fiction')))
if '--check' in sys.argv:
    t=time.time(); c = CheckLibrary(p, db(p)); c.scan_library([], [])
    print('check_s', round(time.time()-t,1))
    for name, items in [('invalid_titles',c.invalid_titles),('extra_titles',c.extra_titles),('invalid_authors',c.invalid_authors),('extra_authors',c.extra_authors),('missing_formats',c.missing_formats),('extra_formats',c.extra_formats),('extra_files',c.extra_files),('missing_covers',c.missing_covers),('extra_covers',c.extra_covers),('failed_folders',c.failed_folders)]:
        print(' ', name, len(items), items[:3])
