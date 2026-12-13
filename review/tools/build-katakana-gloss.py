# 从 JMdict_e.gz 生成 app/crates/core/resources/katakana_en.tsv.gz（片假名<TAB>英文）。
# 用法：python -I review/tools/build-katakana-gloss.py JMdict_e.gz katakana_en.tsv.gz
import gzip, re, sys, xml.etree.ElementTree as ET
src, out = sys.argv[1], sys.argv[2]
KATA = re.compile(r'^[\u30A1-\u30FA\u30FC\u30FD\u30FE\u30FB]+$')
def clean(g):
    g = re.sub(r'\s*\([^)]*\)', '', g).strip()
    return re.sub(r'\s+', ' ', g)
# 去掉说明性前缀（S003 §14.7）：「Japanese idol」→「idol」、「to master」→「master」、冠词；去掉后为空就保留原文。
PREFIX = re.compile(r'^(?:Japanese|to|a|an|the)\s+', re.I)
def trim_prefix(g):
    t = PREFIX.sub('', g, count=1).strip()
    return t or g
best = {}  # kana -> (rank, gloss)
order = 0
for ev, el in ET.iterparse(gzip.open(src), events=('end',)):
    if el.tag != 'entry': continue
    order += 1
    forms = []
    for k in el.findall('k_ele'):
        t = k.findtext('keb')
        if t and KATA.match(t): forms.append((t, bool(k.findall('ke_pri'))))
    for r in el.findall('r_ele'):
        t = r.findtext('reb')
        if t and KATA.match(t): forms.append((t, bool(r.findall('re_pri'))))
    sense = el.find('sense')
    gloss = None
    # 有正常汉字写法、又没有外来语来源的是和语词（植物名、雑魚 等），片假名只是写法，英文释义会误导。
    SPECIAL = ('ateji', 'rarely', 'search-only', 'irregular', 'out-dated')
    native_kanji = any(not any(any(w in (x.text or '') for w in SPECIAL) for x in k.findall('ke_inf')) for k in el.findall('k_ele') if re.search(r'[\u4e00-\u9fff\u3005]', k.findtext('keb') or ''))
    loan = el.find('.//lsource') is not None
    if native_kanji and not loan:
        forms = []
    if forms and sense is not None:
        gl = [clean(g.text or '') for g in sense.findall('gloss') if g.get('g_type') in (None, 'lit', 'fig')]
        gl = [g for g in gl if g]
        if gl:
            short = [g for g in gl if len(g) <= 32]
            gloss = short[0] if short else min(gl, key=len)[:32].rstrip()
            gloss = trim_prefix(gloss)
    if gloss:
        for t, pri in forms:
            for key in {t, t.replace('\u30FB', '')}:
                if len(key) < 2: continue
                rank = (0 if pri else 1, order)
                if key not in best or rank < best[key][0]:
                    best[key] = (rank, gloss)
    el.clear()
lines = sorted(f'{k}\t{v[1]}' for k, v in best.items() if '\t' not in v[1] and '\n' not in v[1])
with gzip.GzipFile(out, 'wb', compresslevel=9, mtime=0) as f:
    f.write(('\n'.join(lines) + '\n').encode('utf-8'))
print(len(lines))
d = dict(l.split('\t') for l in lines)
