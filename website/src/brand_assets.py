"""Original geometric brand artwork. Requires the already-installed Pillow."""
from pathlib import Path
from PIL import Image,ImageDraw,ImageFont
O=Path(__file__).resolve().parent.parent/'site'
green='#234d3c';paper='#f6f3eb';gold='#d4b472'
def mark(size):
 im=Image.new('RGB',(size,size),green);d=ImageDraw.Draw(im);s=size/80
 def pts(a):return [(int(x*s),int(y*s)) for x,y in a]
 d.polygon(pts([(14,29),(24,28),(33,31),(40,36),(47,31),(56,28),(66,29),(66,54),(54,54),(46,57),(40,60),(34,57),(26,54),(14,54)]),fill=paper)
 for a in [[(40,37),(40,59)],[(20,36),(27,37),(35,41)],[(20,43),(27,44),(35,48)],[(45,41),(53,37),(60,36)],[(45,48),(53,44),(60,43)]]: d.line(pts(a),fill=green,width=max(1,int(2*s)))
 d.ellipse((48*s,14*s,58*s,24*s),fill=gold)
 d.arc((20*s,57*s,60*s,69*s),0,180,fill=gold,width=max(1,int(2*s)))
 return im
mark(180).save(O/'assets/apple-touch-icon.png')
mark(64).save(O/'favicon.ico',sizes=[(16,16),(32,32),(48,48),(64,64)])
im=Image.new('RGB',(1200,630),paper);d=ImageDraw.Draw(im)
font='/System/Library/Fonts/Supplemental/Georgia.ttf'
italic='/System/Library/Fonts/Supplemental/Georgia Italic.ttf'
zh='/System/Library/Fonts/Supplemental/Songti.ttc'
def txt(x,y,t,size=40,f=font,fill=green):d.text((x,y),t,font=ImageFont.truetype(f,size),fill=fill)
d.line((60,111,1140,111),fill='#d5d9cc',width=2)
im.paste(mark(54),(60,34));txt(132,38,'Shelfmere',43);txt(355,42,'书屿',34,zh)
txt(62,178,'A quiet home',82);txt(62,273,'for your books.',82,italic)
txt(64,425,'给藏书一个家，给思绪一座岛。',31,zh)
txt(64,537,'Local-first · Calibre-friendly · Reading & notes',23)
d.ellipse((843,189,1103,449),fill='#e2e8d8');d.ellipse((878,429,1070,466),fill='#c6d2ba');im.paste(mark(156),(896,252));d.ellipse((1030,167,1100,237),fill=gold)
im.save(O/'assets/og.png',optimize=True)
print('Created OG 1200x630, favicon and Apple touch icon')
