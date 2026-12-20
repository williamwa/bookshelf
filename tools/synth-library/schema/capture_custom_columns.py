# Run via calibre-debug: creates 20 custom columns of all datatypes in the library at argv[-1].
from calibre.library import db
d = db(__import__('sys').argv[-1]).new_api
cols = [
 ('read','Read','bool',False,{}),
 ('mytext','My Text','text',False,{}),
 ('mytags','My Tags','text',True,{'is_names':False}),
 ('mynames','Translators','text',True,{'is_names':True}),
 ('myint','Pages','int',False,{}),
 ('myfloat','Score','float',False,{}),
 ('mydate','Date Read','datetime',False,{}),
 ('myrating','My Rating','rating',False,{}),
 ('mycomments','Review','comments',False,{}),
 ('myenum','Status','enumeration',False,{'enum_values':['want','reading','done'],'enum_colors':[]}),
 ('myseries','Reading Order','series',False,{}),
 ('shelf','Shelf','text',False,{}),
 ('source','Source','text',False,{}),
 ('isbn13','ISBN13','text',False,{}),
 ('wordcount','Words','int',False,{}),
 ('progress','Progress','float',False,{}),
 ('started','Started','datetime',False,{}),
 ('notes','Notes','comments',False,{}),
 ('genre','Genre','text',True,{'is_names':False}),
 ('lang2','Orig Lang','enumeration',False,{'enum_values':['en','zh','ja','fr','de'],'enum_colors':[]}),
]
for label,name,dt,mult,disp in cols:
    d.create_custom_column(label,name,dt,mult,display=disp)
print('ok')
