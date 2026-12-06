import re, html, sys
OUT = '/home/user/Jnana/docs/prototype/phase12/project/'
L = dict(bg='#F7F7F4', chrome='#EFEFEA', border='#DADAD2', fg='#1E222B', mfg='#5B616C', primary='#2D56C8', green='#2E8070',
         ochre='#8F5A0D', red='#B3362F', pop='#FBFBF9', card='#FFFFFF', kw='#2D56C8', tick='#9BA1AB', sel='rgba(45,86,200,0.08)',
         selstrong='rgba(45,86,200,0.12)', code='#F2F2EE', lnum='#9BA1AB', shade='rgba(0,0,0,.10)')
D = dict(bg='#17191E', chrome='#1B1E24', border='#2C3039', fg='#E4E2DC', mfg='#9AA0AB', primary='#7D9BF0', green='#6CC3A9',
         ochre='#E0AE5C', red='#F07C72', pop='#1E2128', card='#1E2128', kw='#8EA8F5', tick='#5E646F', sel='rgba(125,155,240,0.12)',
         selstrong='rgba(125,155,240,0.16)', code='#17191E', lnum='#6B717C', shade='rgba(0,0,0,.45)')
KW = r'\b(select|from|join|left join|on|where|and|or|group by|order by|having|desc|asc|as|update|set|insert into|values|delete from|count|sum|is null|is not null|interval|now|limit|in|not)\b'
MONO = "font-family:'JetBrains Mono',monospace"

def hl(sql, t, hit=None):
    s = html.escape(sql)
    s = re.sub(KW, lambda m: f'<span style="color:{t["kw"]}">{m.group(0)}</span>', s)
    s = re.sub(r"('[^']*')", lambda m: f'<span style="color:{t["green"]}">{m.group(0)}</span>', s)
    if hit:
        s = re.sub('(?i)(' + re.escape(hit) + ')(?![^<]*>)', lambda m: f'<mark style="background:{t["selstrong"]};color:inherit;border-radius:2px">{m.group(0)}</mark>', s)
    return s

def mark(kind, t):
    if kind == 'w':
        return f'<span style="display:block;width:8px;height:8px;border-radius:4px;background:{t["ochre"]};margin-top:6px"></span>'
    return f'<span style="display:block;width:8px;height:8px;border-radius:4px;border:1.5px solid {t["mfg"]};box-sizing:border-box;margin-top:6px"></span>'

def strip(ticks, t, count=None):
    # ticks: list of (height, kind) kind in '', 'f', 'l'
    out = []
    for h, k in ticks:
        c = {'': t['tick'], 'f': t['red'], 'l': t['primary']}[k]
        out.append(f'<i style="display:block;width:3px;height:{h}px;background:{c}"></i>')
    tail = f'<span style="margin-left:6px;color:{t["mfg"]};font-size:12px">{count}</span>' if count else ''
    return f'<span style="display:flex;align-items:flex-end;gap:2px;height:16px">{"".join(out)}{tail}</span>'

def hlname(name, t, hit):
    s = html.escape(name)
    if hit:
        s = re.sub('(?i)(' + re.escape(hit) + ')', lambda m: f'<mark style="background:{t["selstrong"]};color:inherit;border-radius:2px">{m.group(0)}</mark>', s)
    return s

def two_line(q, t, hit=None, name_size='13.5px'):
    """name on top (when there is one), the compacted SQL always under it."""
    sql_line = f'<div style="{MONO};font-size:12px;line-height:18px;color:{t["mfg"]};white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{hl(q["sql"], t, hit)}</div>'
    if q.get('name'):
        extra = f'<span style="font-weight:400;color:{t["mfg"]};font-size:12px;margin-left:8px">{q["note"]}</span>' if q.get('note') else ''
        top = f'<div style="font-size:{name_size};font-weight:500;line-height:20px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{hlname(q["name"], t, hit)}{extra}</div>'
        return top + sql_line
    # no name yet: the SQL is the row's first line, as today
    return f'<div style="{MONO};font-size:12.5px;line-height:20px;color:{t["fg"]};white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{hl(q["sql"], t, hit)}</div><div style="font-size:12px;line-height:18px;color:{t["mfg"]}">{q.get("sub","No name yet")}</div>'

def full_sql(q, t, hit=None, pad='10px 12px'):
    lines = ''
    if q.get('name'):
        lines += f'<div style="white-space:pre"><span style="color:{t["mfg"]}">-- jnana: </span>{html.escape(q["name"])}</div>'
    for ln in q['full']:
        lines += f'<div style="white-space:pre">{hl(ln, t, hit) if ln else "&#160;"}</div>'
    return f'<div style="{MONO};font-size:12px;line-height:19px;overflow:hidden;padding:{pad};border-radius:6px;background:{t["code"]};border:1px solid {t["border"]}">{lines}</div>'

def doc(title, body, extra_css=''):
    return f'''<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title}</title>
<script src="./support.js"></script>
</head>
<body>
<x-dc>
<helmet>
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600&amp;family=JetBrains+Mono&amp;display=swap">
<style>
body{{margin:0}}
{extra_css}</style>
</helmet>
{body}
</x-dc>
<script type="text/x-dc" data-dc-script data-props='{{"$preview":{{"width":1280,"height":800}}}}'>
class Component extends DCLogic {{
  renderVals() {{ return {{}}; }}
}}
</script>
</body>
</html>
'''


def chrome(t, tabs, active, location, conn='shop-pg'):
    ts = ''.join((f'<span style="color:{t["fg"]};display:flex;gap:8px;align-items:center">{x} <span style="color:{t["mfg"]}">×</span></span>' if x == active else f'<span>{x}</span>') for x in tabs)
    return f'''<div style="height:34px;flex:none;display:flex;align-items:center;padding:0 10px;background:{t["chrome"]};border-bottom:1px solid {t["border"]};color:{t["mfg"]}"><span style="width:110px">◧ ‹ ›</span><span style="display:flex;align-items:center;gap:7px;padding:8px 14px;background:{t["bg"]};color:{t["fg"]};box-shadow:inset 0 -2px 0 {t["primary"]}"><span style="width:7px;height:7px;border-radius:4px;background:{t["green"]}"></span>{conn}</span><span style="padding:0 10px">+</span></div>
  <div style="height:32px;flex:none;display:flex;align-items:center;gap:22px;padding:0 16px;background:{t["chrome"]};border-bottom:1px solid {t["border"]};color:{t["mfg"]};font-size:12.5px">{ts}<span>+</span></div>
  <div style="height:28px;flex:none;display:flex;align-items:center;gap:6px;padding:0 16px;border-bottom:1px solid {t["border"]};color:{t["mfg"]};font-size:12.5px">{location}</div>'''

# ---------- shared queries ----------
REV = dict(name='Revenue by customer, delivered orders', kind='r', tables='customers, orders',
    sql="select c.full_name as customer, c.country, sum(o.total) as revenue from customers c join orders o on o.customer_id = c.id where o.status = 'delivered' group by 1, 2 order by 3 desc",
    full=["select c.full_name as customer, c.country,", "       sum(o.total) as revenue", "from customers c", "join orders o on o.customer_id = c.id", "where o.status = 'delivered'", "group by 1, 2", "order by 3 desc;"],
    ticks=[(11,''),(16,'f'),(12,''),(9,'l')], count='4 runs', res='24 rows', time='07:27')
CLOSE = dict(name='Mark this month’s paid orders as closed', kind='w', tables='orders', write=True,
    sql="update orders set status = 'closed' where status = 'paid' and placed_at >= date_trunc('month', now())",
    full=["update orders set status = 'closed'", "where status = 'paid'", "  and placed_at >= date_trunc('month', now());"],
    ticks=[(13,'l')], res='812 updated', time='07:12')
REFPAY = dict(name='Refunds without a matching payment', note='by Claude Code', kind='r', tables='refunds, payments',
    sql="select r.* from refunds r left join payments p on p.order_id = r.order_id where p.id is null",
    full=["select r.*", "from refunds r", "left join payments p on p.order_id = r.order_id", "where p.id is null;"],
    ticks=[(7,''),(8,'l')], count='2 runs', res='3 rows', time='07:05')
TOP2 = dict(name='Top products by units, last 30 days', note='your name', kind='r', tables='order_items, products',
    sql="select p.name, sum(i.qty) as units from order_items i join products p on p.id = i.product_id where i.created_at > now() - interval '30 days' group by 1 order by 2 desc limit 10",
    full=[], ticks=[(10,'l')], res='10 rows', time='06:58')
TOP1 = dict(name='Top products by units, last 30 days', kind='r', tables='order_items, products',
    sql="select p.name, sum(i.qty) as units from order_items i join products p on p.id = i.product_id group by 1 order by 2 desc limit 10",
    full=[], ticks=[(9,''),(10,''),(9,''),(9,'l')], count='4 runs', res='10 rows', time='06:51')
CNT = dict(name=None, kind='r', tables='customers', sql="select count(*) from customers where country = 'IN'", full=[], ticks=[(5,'l')], res='1 row', time='06:40')

def list_row(q, t, cols, sel=False, hit=None, expand=None, last=False):
    bg = f'background:{t["sel"]};' if sel else ''
    bb = '' if last or expand else f'border-bottom:1px solid {t["border"]};'
    tables = html.escape(q['tables']) + (f' <span style="color:{t["ochre"]}">changed</span>' if q.get('write') else '')
    r = f'''<div style="display:grid;grid-template-columns:{cols};gap:14px;align-items:start;padding:8px 16px;{bg}{bb}">
  {mark(q['kind'], t)}
  <div style="min-width:0">{two_line(q, t, hit)}</div>
  <span style="color:{t["mfg"]};font-size:12.5px;line-height:20px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{tables}</span>
  <span style="padding-top:2px">{strip(q['ticks'], t, q.get('count'))}</span>
  <span style="font-size:12.5px;line-height:20px;text-align:right">{q['res']}</span>
  <span style="color:{t["mfg"]};font-size:12px;line-height:20px;text-align:right">{q['time']}</span>
</div>'''
    if expand:
        r += f'<div style="padding:2px 16px 12px 46px;{bg}border-bottom:1px solid {t["border"]}">{expand}</div>'
    return r

def catalog_row(t, cols, sel=False):
    return f'''<div style="display:grid;grid-template-columns:{cols};gap:14px;align-items:start;padding:8px 16px;background:{t["chrome"]}">
  <span style="color:{t["mfg"]};font-size:12px;line-height:20px">▸</span>
  <div style="min-width:0"><div style="font-size:13px;line-height:20px;color:{t["mfg"]}">Jnana read the catalog</div><div style="{MONO};font-size:12px;line-height:18px;color:{t["mfg"]};white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{hl("select a.attname, format_type(a.atttypid, a.atttypmod) from pg_attribute a where a.attrelid = $1", t)}</div></div>
  <span style="color:{t["mfg"]};font-size:12.5px;line-height:20px">columns of 6 tables</span>
  <span style="padding-top:2px">{strip([(5,''),(5,''),(6,''),(5,''),(4,''),(5,'')], t, '14')}</span>
  <span style="font-size:12.5px;line-height:20px;text-align:right;color:{t["mfg"]}">hidden</span>
  <span style="color:{t["mfg"]};font-size:12px;line-height:20px;text-align:right">07:26</span>
</div>'''

def write(name, s):
    open(OUT + name, 'w').write(s)

# ---------- RowAnatomy (light) ----------
t = L
COLS = '16px minmax(0,1fr) 150px 110px 90px 56px'
today_cols = '80px 70px minmax(0,1fr) 80px 90px'
def trow(time, who, sql, ms, res, last=False):
    bb = '' if last else f'border-bottom:1px solid {t["border"]};'
    return f'<div style="display:grid;grid-template-columns:{today_cols};gap:14px;padding:6px 14px;{bb}"><span style="{MONO};color:{t["mfg"]}">{time}</span><span>{who}</span><span style="{MONO};white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{html.escape(sql)}</span><span style="text-align:right">{ms}</span><span>{res}</span></div>'
body = f'''<div style="width:1280px;height:800px;box-sizing:border-box;padding:28px 44px;background:{t["bg"]};color:{t["fg"]};font-family:Inter,sans-serif;font-size:13px;overflow:hidden">
  <h1 style="margin:0;font-size:20px;font-weight:600">The name goes on top; the query stays</h1>
  <div style="color:{t["mfg"]};margin-top:4px">Every list of queries uses one row. The name is a heading above the compacted SQL, never instead of it. Select a row and the SQL opens in full.</div>

  <div style="margin-top:18px;font-weight:600">Today</div>
  <div style="margin-top:6px;border:1px solid {t["border"]};border-radius:8px;background:{t["card"]};overflow:hidden;font-size:12.5px">
    {trow('07:27:06','You',REV['sql'],'42.9 ms','24 rows')}
    {trow('07:26:03','Jnana','SELECT a.attname, format_type(a.atttypid, a.atttypmod) FROM pg_attribute a','3.90 ms','7 rows')}
    {trow('07:25:49','You',REV['sql'],'59.3 ms','24 rows', True)}
  </div>

  <div style="margin-top:18px;font-weight:600">With names</div>
  <div style="margin-top:6px;border:1px solid {t["border"]};border-radius:8px;background:{t["card"]};overflow:hidden">
    {list_row(REV, t, COLS)}
    {list_row(CLOSE, t, COLS, sel=True, expand=full_sql(CLOSE, t))}
    {list_row(CNT, t, COLS)}
    {catalog_row(t, COLS)}
  </div>

  <div style="display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:22px;margin-top:16px;font-size:12px;line-height:17px;color:{t["mfg"]}">
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">Name above, SQL below</div>The name is Inter, the SQL stays in mono on its own line, cut to the width. Search matches both.</div>
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">Selected: the whole query</div>The selected row opens to the full SQL with its -- jnana: line, laid out as written. Palettes show it in the preview.</div>
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">The mark and the run strip</div>A ring reads, an ochre dot writes. One tick per run: height is time, red failed, blue latest.</div>
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">No name yet</div>The SQL is the first line, as today, with “No name yet” under it. Nothing is hidden.</div>
  </div>
</div>'''
write('RowAnatomy.dc.html', doc('A query row, name and SQL', body))

# ---------- Activity (light) ----------
COLS = '16px minmax(0,1fr) 160px 110px 96px 56px'
ed = lambda ln: f'<div style="display:grid;grid-template-columns:48px 1fr"><span style="color:{t["lnum"]};text-align:right;padding-right:12px">{ln[0]}</span><span>{ln[1]}</span></div>'
detail = full_sql(REV, t) + f'''<div style="display:flex;gap:22px;margin-top:8px;font-size:12px;color:{t["mfg"]}">
  <span>Last run 42.9 ms, slowest 61.0 ms</span>
  <span><span style="color:{t["red"]}">Failed once</span> at 07:24: column o.totl does not exist</span>
  <span style="flex:1"></span>
  <span style="color:{t["primary"]}">Open</span><span style="color:{t["primary"]}">Run it</span><span style="color:{t["primary"]}">Show runs</span>
</div>'''
body = f'''<div style="width:1280px;height:800px;background:{t["bg"]};color:{t["fg"]};font-family:Inter,sans-serif;font-size:13px;overflow:hidden;display:flex;flex-direction:column">
  {chrome(t, ['Revenue by customer, delivered orders', 'month_end.sql', 'Terminal'], 'Revenue by customer, delivered orders', 'shop-pg / shop / public / <span style="color:'+t["fg"]+'">Revenue by customer, delivered orders</span>')}
  <div style="height:56px;flex:none;padding:8px 0;{MONO};font-size:12.5px;line-height:21px;overflow:hidden">
    <div style="display:grid;grid-template-columns:48px 1fr"><span style="color:{t["lnum"]};text-align:right;padding-right:12px">1</span><span style="color:{t["mfg"]}">-- jnana: Revenue by customer, delivered orders</span></div>
    <div style="display:grid;grid-template-columns:48px 1fr"><span style="color:{t["lnum"]};text-align:right;padding-right:12px">2</span><span>{hl(REV['full'][0], t)}</span></div>
  </div>
  <div style="flex:1;border-top:1px solid {t["border"]};background:{t["pop"]};display:flex;flex-direction:column;overflow:hidden">
    <div style="display:flex;align-items:center;gap:18px;padding:0 16px;height:38px;flex:none;border-bottom:1px solid {t["border"]}">
      <span style="font-weight:600">Activity</span>
      <span style="color:{t["mfg"]}">Messages</span>
      <span style="flex:1"></span>
      <span style="width:300px;padding:4px 10px;border:1px solid {t["border"]};border-radius:6px;background:{t["card"]};color:{t["mfg"]};font-size:12.5px">Filter by name, table or SQL</span>
      <span style="display:flex;align-items:center;gap:6px;color:{t["mfg"]};font-size:12.5px"><span style="width:26px;height:15px;border-radius:8px;background:{t["border"]};position:relative"><span style="position:absolute;left:2px;top:2px;width:11px;height:11px;border-radius:6px;background:#FFFFFF"></span></span>Show Jnana’s reads</span>
    </div>
    {list_row(REV, t, COLS, sel=True, expand=detail)}
    {list_row(CLOSE, t, COLS)}
    {list_row(REFPAY, t, COLS)}
    {list_row(TOP2, t, COLS)}
    {list_row(TOP1, t, COLS)}
    {list_row(CNT, t, COLS)}
    {catalog_row(t, COLS)}
  </div>
</div>'''
write('Activity.dc.html', doc('Activity, name and SQL', body))

# ---------- TerminalSearch (dark) ----------
t = D
R1 = dict(name='Customers with more than two refunds', note='by Claude Code', kind='r', tables='refunds, customers',
    sql="select c.full_name, count(*) from refunds r join customers c on c.id = r.customer_id group by 1 having count(*) > 2",
    full=["select c.full_name, count(*)", "from refunds r", "join customers c on c.id = r.customer_id", "group by 1", "having count(*) > 2;"],
    ticks=[(9,''),(8,'l')], count='2 runs', res='14 rows', time='07:31')
R2 = dict(name='Refunds in the last 7 days', kind='r', tables='refunds',
    sql="select * from refunds where created_at > now() - interval '7 days' order by created_at desc",
    ticks=[(6,''),(7,''),(12,'f'),(6,''),(7,''),(6,'l')], count='6 runs', res='38 rows', time='yesterday', full=[])
R3 = dict(name='Close refunded orders', kind='w', tables='orders', write=True,
    sql="update orders set status = 'closed' where id in (select order_id from refunds where status = 'approved')",
    ticks=[(11,'l')], res='19 updated', time='Dec 2', full=[])
R4 = dict(name=None, kind='r', tables='refunds', sql="select * from refunds where amount > 500", ticks=[(5,'l')], res='4 rows', time='Nov 28', full=[])
COLS = '16px minmax(0,1fr) 150px 110px 90px 70px'
body = f'''<div style="width:1280px;height:800px;background:{t["bg"]};color:{t["fg"]};font-family:Inter,sans-serif;font-size:13px;overflow:hidden;display:flex;flex-direction:column">
  {chrome(t, ['month_end.sql', 'Terminal', 'customers'], 'Terminal', 'shop-pg / <span style="color:'+t["fg"]+'">Terminal 1</span><span style="flex:1"></span>jnana@shop, its own session')}
  <div style="flex:1;padding:14px 22px;{MONO};font-size:12.5px;line-height:21px;color:{t["mfg"]}">
    <div>jnana@shop ❯ <span style="color:{t["fg"]}">{hl("select count(*) from orders where status = 'paid';", t)}</span></div>
    <div>1 row, 3 ms</div>
  </div>
  <div style="flex:none;margin:0 22px 18px;border:1px solid {t["border"]};border-radius:10px;background:{t["pop"]};box-shadow:0 14px 40px {t["shade"]};overflow:hidden">
    <div style="display:flex;align-items:center;gap:10px;padding:10px 16px;border-bottom:1px solid {t["border"]}">
      <span style="color:{t["mfg"]};font-size:12.5px">Search history</span>
      <span style="{MONO};font-size:12.5px">refund<span style="display:inline-block;width:7px;height:15px;background:{t["primary"]};vertical-align:-2px;margin-left:1px"></span></span>
      <span style="flex:1"></span>
      <span style="color:{t["mfg"]};font-size:12px">Matches names, tables and SQL on this connection</span>
    </div>
    {list_row(R1, t, COLS, sel=True, hit='refund', expand=full_sql(R1, t, 'refund'))}
    {list_row(R2, t, COLS, hit='refund')}
    {list_row(R3, t, COLS, hit='refund')}
    {list_row(R4, t, COLS, hit='refund', last=True)}
    <div style="display:flex;gap:20px;padding:8px 16px;border-top:1px solid {t["border"]};font-size:12px;color:{t["mfg"]}">
      <span><span style="color:{t["fg"]}">↵</span> put the SQL at the prompt</span>
      <span><span style="color:{t["fg"]}">⌃R</span> older matches</span>
      <span><span style="color:{t["fg"]}">Esc</span> back</span>
      <span style="flex:1"></span>
      <span>The prompt gets the SQL; the name stays with the run in History.</span>
    </div>
  </div>
</div>'''
write('TerminalSearch.dc.html', doc('Terminal history search', body))

# ---------- HistoryPalette ⌘Y (light) ----------
t = L
def prow(q, sel=False, hit=None, where=''):
    bg = f'background:{t["selstrong"]};' if sel else ''
    return f'''<div style="display:grid;grid-template-columns:16px minmax(0,1fr) auto;gap:10px;align-items:start;margin:0 6px;padding:6px 8px;border-radius:6px;{bg}">
  {mark(q['kind'], t)}
  <div style="min-width:0">{two_line(q, t, hit, '13px')}</div>
  <div style="display:flex;flex-direction:column;align-items:flex-end;gap:2px"><span style="color:{t["mfg"]};font-size:12px;line-height:20px">{q['time']}</span>{strip(q['ticks'], t)}</div>
</div>'''
H1 = dict(REV, time='2 min ago'); H2 = dict(CLOSE, time='07:12'); H3 = dict(REFPAY, time='07:05')
H4 = dict(TOP2, time='06:58'); H5 = dict(CNT, time='06:40')
H6 = dict(name='Orders still open, by status', kind='r', tables='orders', sql="select status, count(*) from orders where status not in ('closed', 'cancelled') group by 1", ticks=[(6,''),(6,'l')], time='yesterday')
kv = lambda k, v: f'<span style="color:{t["mfg"]}">{k}</span><span>{v}</span>'
body = f'''<div style="position:relative;width:1280px;height:800px;overflow:hidden;background:{t["bg"]};color:{t["fg"]};font-family:Inter,sans-serif;font-size:13px">
  <div style="position:absolute;inset:0;display:grid;grid-template-rows:34px 32px 1fr 26px">
    <div style="display:flex;align-items:center;padding:0 10px;background:{t["chrome"]};border-bottom:1px solid {t["border"]};color:{t["mfg"]}"><span style="width:110px">◧ ‹ ›</span><span style="padding:8px 14px;color:{t["fg"]};box-shadow:inset 0 -2px 0 {t["primary"]}">shop-pg</span></div>
    <div style="background:{t["chrome"]};border-bottom:1px solid {t["border"]}"></div>
    <div></div>
    <div style="background:{t["chrome"]};border-top:1px solid {t["border"]}"></div>
    <div style="position:absolute;inset:0;background:rgba(30,34,43,0.28)"></div>
  </div>
  <div role="dialog" aria-label="Command palette" style="position:absolute;top:48px;left:150px;width:980px;height:580px;display:grid;grid-template-rows:48px 34px 1fr 42px;background:{t["pop"]};border:1px solid {t["border"]};border-radius:10px;box-shadow:0 18px 50px rgba(0,0,0,.18);overflow:hidden">
    <div style="display:flex;align-items:center;gap:10px;padding:0 14px;border-bottom:1px solid {t["border"]};font-size:14px">
      <span style="color:{t["mfg"]}">⌕</span><span style="padding:2px 8px;border-radius:5px;background:{t["selstrong"]};color:{t["primary"]};font-size:13px">! Queries</span><span style="color:{t["mfg"]}">Search names, tables or SQL</span>
    </div>
    <div style="display:flex;align-items:center;gap:14px;padding:0 14px;border-bottom:1px solid {t["border"]};font-size:12.5px;color:{t["mfg"]}">
      <span>All</span><span>Actions &gt;</span><span>Tabs @</span><span>Connections +</span><span>Tables #</span><span>Files /</span><span style="padding:2px 7px;border-radius:5px;background:{t["card"]};box-shadow:0 0 0 1px {t["border"]};color:{t["fg"]}">Queries !</span><span style="flex:1"></span><span>Show Jnana’s reads</span><span style="width:26px;height:15px;border-radius:8px;background:{t["border"]};position:relative"><span style="position:absolute;left:2px;top:2px;width:11px;height:11px;border-radius:6px;background:#FFFFFF"></span></span>
    </div>
    <div style="display:grid;grid-template-columns:minmax(0,1fr) 400px;min-height:0">
      <div style="padding:6px 0;border-right:1px solid {t["border"]};overflow:hidden">
        <div style="display:flex;justify-content:space-between;padding:6px 14px 3px;font-size:12px"><span style="font-weight:600">Today</span><span style="color:{t["mfg"]}">shop-pg, latest first</span></div>
        {prow(H1, sel=True)}
        {prow(H2)}
        {prow(H3)}
        {prow(H4)}
        {prow(H5)}
        <div style="display:flex;justify-content:space-between;padding:8px 14px 3px;font-size:12px"><span style="font-weight:600">Yesterday</span></div>
        {prow(H6)}
      </div>
      <div style="padding:14px 18px;overflow:hidden">
        <div style="font-weight:600;font-size:14px">{REV['name']}</div>
        <div style="color:{t["mfg"]};font-size:12.5px;margin:3px 0 10px">Named by Jnana in a query tab on shop-pg</div>
        {full_sql(REV, t)}
        <div style="display:grid;grid-template-columns:96px minmax(0,1fr);gap:4px 10px;margin-top:12px;font-size:12.5px">
          {kv('Last run', '2 min ago, 24 rows in 42.9 ms')}
          {kv('Runs', f'<span style="display:inline-flex;vertical-align:middle;margin-right:8px">{strip(REV["ticks"], t)}</span>4, one failed')}
          {kv('Tables', 'customers, orders')}
        </div>
        <div style="margin-top:12px;padding-top:8px;border-top:1px solid {t["border"]};font-size:12.5px">
          <div style="display:flex;justify-content:space-between;padding:2px 0"><span>Open in a new tab</span><span style="color:{t["mfg"]};font-size:12px">Enter</span></div>
          <div style="display:flex;justify-content:space-between;padding:2px 0"><span>Run it</span><span style="color:{t["mfg"]};font-size:12px">⌘Enter</span></div>
          <div style="display:flex;justify-content:space-between;padding:2px 0"><span>Show all runs</span><span style="color:{t["mfg"]};font-size:12px"></span></div>
          <div style="display:flex;justify-content:space-between;padding:2px 0"><span>Copy SQL</span><span style="color:{t["mfg"]};font-size:12px">⌘C</span></div>
        </div>
      </div>
    </div>
    <div style="display:flex;align-items:center;gap:8px;padding:0 14px;border-top:1px solid {t["border"]};font-size:12.5px;color:{t["mfg"]}">
      <span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">↑↓</span> Navigate
      <span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">Tab</span> Scope
      <span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">Esc</span> Close
      <span style="flex:1"></span>
      <span style="color:{t["fg"]};font-weight:500">Open in a new tab</span><span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">Enter</span>
      <span style="color:{t["fg"]}">Run it</span><span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">⌘Enter</span>
      <span style="color:{t["fg"]}">Actions</span><span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">⌘K</span>
    </div>
  </div>
  <div style="position:absolute;left:150px;top:648px;width:980px;display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:24px;font-size:12px;line-height:17px;color:{t["mfg"]}">
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">What changes from today</div>Each row was the SQL alone with “ok, 24 rows, 42.9 ms, 4 runs” under it. Now the name sits above the SQL, and the runs become the strip on the right.</div>
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">The SQL is always there</div>Compacted to one line in the list, in full in the preview with its -- jnana: line. A query with no name shows its SQL first, as today.</div>
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">Grouped by day</div>Runs fold one row per query, latest first, under Today, Yesterday and dates. Jnana’s own catalog reads stay out unless you switch them on.</div>
  </div>
</div>'''
write('HistoryPalette.dc.html', doc('History palette, ⌘Y', body))

# ---------- HistoryPaletteSearch ⌘Y with text typed (dark) ----------
t = D
S1 = dict(R1, time='07:31'); S2 = dict(R2); S3 = dict(R3); S4 = dict(R4)
S5 = dict(name='Approved refunds in the last 30 days', kind='r', tables='refunds, customers', note='was Refunds in the last 7 days',
    sql="select r.id, r.amount, c.full_name from refunds r join customers c on c.id = r.customer_id where r.status = 'approved'", ticks=[(8,'l')], time='Dec 1')
def prowd(q, sel=False, hit=None):
    bg = f'background:{t["selstrong"]};' if sel else ''
    return f'''<div style="display:grid;grid-template-columns:16px minmax(0,1fr) auto;gap:10px;align-items:start;margin:0 6px;padding:6px 8px;border-radius:6px;{bg}">
  {mark(q['kind'], t)}
  <div style="min-width:0">{two_line(q, t, hit, '13px')}</div>
  <div style="display:flex;flex-direction:column;align-items:flex-end;gap:2px"><span style="color:{t["mfg"]};font-size:12px;line-height:20px">{q['time']}</span>{strip(q['ticks'], t)}</div>
</div>'''
kv = lambda k, v: f'<span style="color:{t["mfg"]}">{k}</span><span>{v}</span>'
body = f'''<div style="position:relative;width:1280px;height:800px;overflow:hidden;background:{t["bg"]};color:{t["fg"]};font-family:Inter,sans-serif;font-size:13px">
  <div style="position:absolute;inset:0;background:rgba(8,9,12,0.55)"></div>
  <div role="dialog" aria-label="Command palette" style="position:absolute;top:48px;left:150px;width:980px;height:580px;display:grid;grid-template-rows:48px 34px 1fr 42px;background:{t["pop"]};border:1px solid {t["border"]};border-radius:10px;box-shadow:0 18px 50px rgba(0,0,0,.45);overflow:hidden">
    <div style="display:flex;align-items:center;gap:10px;padding:0 14px;border-bottom:1px solid {t["border"]};font-size:14px">
      <span style="color:{t["mfg"]}">⌕</span><span style="padding:2px 8px;border-radius:5px;background:{t["selstrong"]};color:{t["primary"]};font-size:13px">! Queries</span><span>refund</span>
    </div>
    <div style="display:flex;align-items:center;gap:14px;padding:0 14px;border-bottom:1px solid {t["border"]};font-size:12.5px;color:{t["mfg"]}">
      <span>All</span><span>Actions &gt;</span><span>Tabs @</span><span>Connections +</span><span>Tables #</span><span>Files /</span><span style="padding:2px 7px;border-radius:5px;background:{t["chrome"]};box-shadow:0 0 0 1px {t["border"]};color:{t["fg"]}">Queries !</span><span style="flex:1"></span><span>5 matches</span>
    </div>
    <div style="display:grid;grid-template-columns:minmax(0,1fr) 400px;min-height:0">
      <div style="padding:6px 0;border-right:1px solid {t["border"]};overflow:hidden">
        <div style="display:flex;justify-content:space-between;padding:6px 14px 3px;font-size:12px"><span style="font-weight:600">Name matches</span><span style="color:{t["mfg"]}">first</span></div>
        {prowd(S1, sel=True, hit='refund')}
        {prowd(S2, hit='refund')}
        {prowd(S3, hit='refund')}
        {prowd(S5, hit='refund')}
        <div style="display:flex;justify-content:space-between;padding:8px 14px 3px;font-size:12px"><span style="font-weight:600">SQL matches</span></div>
        {prowd(S4, hit='refund')}
      </div>
      <div style="padding:14px 18px;overflow:hidden">
        <div style="font-weight:600;font-size:14px">{R1['name']}</div>
        <div style="color:{t["mfg"]};font-size:12.5px;margin:3px 0 10px">Named by Claude Code in terminal shop-pg 1</div>
        {full_sql(R1, t, 'refund')}
        <div style="display:grid;grid-template-columns:96px minmax(0,1fr);gap:4px 10px;margin-top:12px;font-size:12.5px">
          {kv('Last run', '07:31, 14 rows in 22 ms')}
          {kv('Runs', '2, both by Claude Code')}
          {kv('Why', 'You asked who refunds most often')}
        </div>
      </div>
    </div>
    <div style="display:flex;align-items:center;gap:8px;padding:0 14px;border-top:1px solid {t["border"]};font-size:12.5px;color:{t["mfg"]}">
      <span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">↑↓</span> Navigate
      <span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">Esc</span> Close
      <span style="flex:1"></span>
      <span style="color:{t["fg"]};font-weight:500">Open in a new tab</span><span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">Enter</span>
      <span style="color:{t["fg"]}">Run it</span><span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]}">⌘Enter</span>
    </div>
  </div>
  <div style="position:absolute;left:150px;top:648px;width:980px;display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:24px;font-size:12px;line-height:17px;color:{t["mfg"]}">
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">Typing searches both</div>The match is marked in the name and in the SQL line. Name matches come first, then matches only in the SQL.</div>
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">Old names still find it</div>A renamed query is found by any name it had; the row says the earlier one.</div>
    <div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">Agents’ runs too</div>Runs an agent made carry its name and its reason, shown in the preview.</div>
  </div>
</div>'''
write('HistoryPaletteSearch.dc.html', doc('History palette search', body))
print('ok')

# ---------- Elsewhere (light): ⌘E and History keep the SQL; the Scripts tree shows names only ----------
t = L
def erow(q, line, sel=False, last=False):
    bg = f'background:{t["selstrong"]};' if sel else ''
    bb = '' if last else f'border-bottom:1px solid {t["border"]};'
    return f'''<div style="display:grid;grid-template-columns:16px minmax(0,1fr) auto;gap:10px;align-items:start;padding:6px 12px;{bg}{bb}">
  {mark(q['kind'], t)}<div style="min-width:0">{two_line(q, t, None, '13px')}</div><span style="color:{t["mfg"]};font-size:12px;line-height:20px">{line}</span></div>'''
E1 = dict(name='Revenue by country this month', kind='r', sql="select c.country, sum(o.total) from orders o join customers c on c.id = o.customer_id where o.placed_at >= date_trunc('month', now()) group by 1")
E2 = dict(name=None, kind='r', sql="-- totals for the finance sheet\nselect sum(total) from orders where status = 'closed'".split('\n')[1])
E3 = dict(name='Orders still open, by status', kind='r', sql="select status, count(*) from orders where status not in ('closed', 'cancelled') group by 1")
E4 = dict(name='Mark this month’s paid orders as closed', kind='w', sql=CLOSE['sql'])
H_1 = dict(name='Approved refunds in the last 30 days', kind='r', sql="select r.id, r.amount, c.full_name from refunds r join customers c on c.id = r.customer_id where r.status = 'approved'")
H_2 = dict(name='Refunds in the last 7 days', note='now Approved refunds in the…', kind='r', sql="select * from refunds where created_at > now() - interval '7 days'")
H_3 = dict(name='Largest refunds by customer', note='by Claude Code', kind='r', sql="select c.full_name, max(r.amount) from refunds r join customers c on c.id = r.customer_id group by 1")
tree = lambda pad, txt, right='', grey=False, sel=False: f'<div style="display:flex;justify-content:space-between;gap:8px;padding:0 14px 0 {pad}px;{"background:"+t["selstrong"]+";" if sel else ""}{"color:"+t["mfg"]+";" if grey else ""}"><span style="white-space:nowrap;overflow:hidden;text-overflow:ellipsis">{txt}</span><span style="color:{t["mfg"]};font-size:12px">{right}</span></div>'
qicon = lambda k: f'<span style="display:inline-block;width:7px;height:7px;border-radius:4px;margin-right:8px;vertical-align:1px;' + (f'background:{t["ochre"]}' if k=='w' else f'border:1.5px solid {t["mfg"]};box-sizing:border-box') + '"></span>'
body = f'''<div style="width:1280px;height:800px;box-sizing:border-box;padding:28px 44px;background:{t["bg"]};color:{t["fg"]};font-family:Inter,sans-serif;font-size:13px;overflow:hidden">
  <h1 style="margin:0;font-size:20px;font-weight:600">Names everywhere a query shows up</h1>
  <div style="color:{t["mfg"]};margin-top:4px">Lists of queries show the name above the SQL. The Scripts tree is for finding your way around files, so there the name stands alone.</div>
  <div style="display:grid;grid-template-columns:minmax(0,1.15fr) minmax(0,1.15fr) minmax(0,0.85fr);gap:24px;margin-top:20px">
    <div>
      <div style="font-weight:600">Statements in this file <span style="font-weight:400;color:{t["mfg"]}">⌘E</span></div>
      <div style="color:{t["mfg"]};font-size:12px;margin:2px 0 8px;line-height:17px">Was “Statement 1, line 3” and the SQL. Now the name, the SQL under it, the line on the right.</div>
      <div style="background:{t["pop"]};border:1px solid {t["border"]};border-radius:8px;box-shadow:0 6px 18px {t["shade"]};overflow:hidden">
        <div style="padding:8px 12px;border-bottom:1px solid {t["border"]};color:{t["mfg"]}">⌕ Filter by name or SQL</div>
        {erow(E1, 'line 3', sel=True)}
        {erow(E2, 'line 9')}
        {erow(E3, 'line 12')}
        {erow(E4, 'line 19', last=True)}
      </div>
      <div style="color:{t["mfg"]};font-size:12px;margin-top:8px;line-height:17px">Line 9 has your own comment above it, so Jnana leaves it unnamed: its SQL leads.</div>
    </div>
    <div>
      <div style="font-weight:600">History</div>
      <div style="color:{t["mfg"]};font-size:12px;margin:2px 0 8px;line-height:17px">Each run keeps the name it had then, with its SQL.</div>
      <div style="background:{t["card"]};border:1px solid {t["border"]};border-radius:8px;overflow:hidden">
        <div style="padding:8px 12px;border-bottom:1px solid {t["border"]}">⌕ refund</div>
        {erow(H_1, '10:41')}
        {erow(H_2, '10:12')}
        {erow(H_3, '5 Dec', last=True)}
      </div>
      <div style="color:{t["mfg"]};font-size:12px;margin-top:8px;line-height:17px">Agents’ runs are named the same way, so you find what an agent ran by what it did, and see exactly what it ran.</div>
    </div>
    <div>
      <div style="font-weight:600">Scripts sidebar</div>
      <div style="color:{t["mfg"]};font-size:12px;margin:2px 0 8px;line-height:17px">Files open to their queries, by name. A query without a Jnana name is Query 1, Query 2, by its place in the file.</div>
      <div style="background:{t["chrome"]};border:1px solid {t["border"]};border-radius:8px;padding:10px 0;line-height:26px">
        <div style="margin:0 10px 6px;padding:0 8px;border:1px solid {t["border"]};border-radius:6px;background:{t["card"]};color:{t["mfg"]}">⌕ Filter files and queries</div>
        {tree(14, '▾ finance')}
        {tree(30, '▾ month_end.sql')}
        {tree(46, qicon('r') + 'Revenue by country this month', '3', sel=True)}
        {tree(46, qicon('r') + 'Query 2', '9', grey=True)}
        {tree(46, qicon('r') + 'Orders still open, by status', '12')}
        {tree(46, qicon('w') + 'Mark this month’s paid orders as closed', '19')}
        {tree(30, '▾ refund_audit.sql')}
        {tree(46, qicon('r') + 'Query 1', '1', grey=True)}
        {tree(46, qicon('r') + 'Refunds without a matching payment', '3')}
        {tree(30, '▸ payments_checks.sql')}
        {tree(14, '▸ scratch')}
      </div>
      <div style="color:{t["mfg"]};font-size:12px;margin-top:8px;line-height:17px">Query N is a label, never written to the file, and the number follows the query’s place. Select one to open the file at it. The filter matches names; hovering a query shows its SQL.</div>
    </div>
  </div>
</div>'''
write('Elsewhere.dc.html', doc('Names everywhere', body))


# ======================= v2: one Queries palette, three boards =======================
def kbd(t, k): return f'<span style="padding:1px 6px;border:1px solid {t["border"]};border-radius:4px;color:{t["fg"]};font-size:12px">{k}</span>'
def qrow(t, q, sel=False, hit=None):
    bg = f'background:{t["selstrong"]};' if sel else ''
    st = strip(q['ticks'], t) if q.get('ticks') else ''
    return f'''<div style="display:grid;grid-template-columns:16px minmax(0,1fr) auto;gap:10px;align-items:start;margin:0 6px;padding:6px 8px;border-radius:6px;{bg}">
  {mark(q['kind'], t)}
  <div style="min-width:0">{two_line(q, t, hit, '13px')}</div>
  <div style="display:flex;flex-direction:column;align-items:flex-end;gap:2px;min-width:64px"><span style="color:{t["mfg"]};font-size:12px;line-height:20px;white-space:nowrap">{q['where']}</span>{st}</div>
</div>'''
def orow(t, icon, label, meta, hit=None):
    lab = hlname(label, t, hit)
    return f'<div style="display:grid;grid-template-columns:16px minmax(0,1fr) auto;gap:10px;align-items:center;margin:0 6px;padding:5px 8px;border-radius:6px"><span style="color:{t["mfg"]};font-size:12px;text-align:center">{icon}</span><span>{lab}</span><span style="color:{t["mfg"]};font-size:12px">{meta}</span></div>'
def sect(t, title, right=''):
    return f'<div style="display:flex;justify-content:space-between;padding:8px 14px 3px;font-size:12px"><span style="font-weight:600">{title}</span><span style="color:{t["mfg"]}">{right}</span></div>'
def backdrop(t, dim):
    return f'''<div style="position:absolute;inset:0;display:flex;flex-direction:column">
    {chrome(t, ['Approved refunds in the last 30 days', 'month_end.sql', 'Terminal'], 'Approved refunds in the last 30 days', 'shop-pg / shop / public / Approved refunds in the last 30 days')}
    <div style="flex:1"></div><div style="height:26px;background:{t["chrome"]};border-top:1px solid {t["border"]}"></div>
    <div style="position:absolute;inset:0;background:{dim}"></div></div>'''
def palette(t, dim, chip, typed, scopes_sel, right_note, rows, preview, enter_note, notes):
    scopes = ['All', 'Actions &gt;', 'Tabs @', 'Connections +', 'Tables #', 'Files /', 'Queries !']
    sc = ''.join((f'<span style="padding:2px 7px;border-radius:5px;background:{t["card"]};box-shadow:0 0 0 1px {t["border"]};color:{t["fg"]}">{x}</span>' if x.startswith(scopes_sel) else f'<span>{x}</span>') for x in scopes)
    chipel = f'<span style="padding:2px 8px;border-radius:5px;background:{t["selstrong"]};color:{t["primary"]};font-size:13px">{chip}</span>' if chip else ''
    inp = f'<span>{typed}</span>' if typed else f'<span style="color:{t["mfg"]}">Search names, tables or SQL</span>'
    nts = ''.join(f'<div><div style="color:{t["fg"]};font-weight:600;font-size:13px;margin-bottom:3px">{h}</div>{b}</div>' for h, b in notes)
    return f'''<div style="position:relative;width:1280px;height:800px;overflow:hidden;background:{t["bg"]};color:{t["fg"]};font-family:Inter,sans-serif;font-size:13px">
  {backdrop(t, dim)}
  <div role="dialog" aria-label="Command palette" style="position:absolute;top:48px;left:150px;width:980px;height:580px;display:grid;grid-template-rows:48px 34px 1fr 42px;background:{t["pop"]};border:1px solid {t["border"]};border-radius:10px;box-shadow:0 18px 48px {t["shade"]};overflow:hidden">
    <div style="display:flex;align-items:center;gap:10px;padding:0 14px;border-bottom:1px solid {t["border"]};font-size:14px"><span style="color:{t["mfg"]}">⌕</span>{chipel}{inp}</div>
    <div style="display:flex;align-items:center;gap:14px;padding:0 14px;border-bottom:1px solid {t["border"]};font-size:12.5px;color:{t["mfg"]}">{sc}<span style="flex:1"></span><span>{right_note}</span></div>
    <div style="display:grid;grid-template-columns:minmax(0,1fr) 400px;min-height:0">
      <div style="padding:2px 0;border-right:1px solid {t["border"]};overflow:hidden">{rows}</div>
      <div style="padding:14px 18px;overflow:hidden">{preview}</div>
    </div>
    <div style="display:flex;align-items:center;gap:8px;padding:0 14px;border-top:1px solid {t["border"]};font-size:12.5px;color:{t["mfg"]}">
      {kbd(t,'↑↓')} Navigate {kbd(t,'Tab')} Scope {kbd(t,'Esc')} Close<span style="flex:1"></span>
      <span style="color:{t["fg"]};font-weight:500">Open</span>{kbd(t,'Enter')}<span style="color:{t["fg"]}">Run it</span>{kbd(t,'⌘Enter')}<span style="color:{t["fg"]}">Actions</span>{kbd(t,'⌘K')}
    </div>
  </div>
  <div style="position:absolute;left:150px;top:648px;width:980px;display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:24px;font-size:12px;line-height:17px;color:{t["mfg"]}">{nts}</div>
</div>'''
def preview(t, q, origin, facts, opens, hit=None):
    kv = ''.join(f'<span style="color:{t["mfg"]}">{k}</span><span>{v}</span>' for k, v in facts)
    act = lambda a, k='': f'<div style="display:flex;justify-content:space-between;padding:2px 0"><span>{a}</span><span style="color:{t["mfg"]};font-size:12px">{k}</span></div>'
    return f'''<div style="font-weight:600;font-size:14px">{hlname(q["name"], t, hit)}</div>
        <div style="color:{t["mfg"]};font-size:12.5px;margin:3px 0 10px">{origin}</div>
        {full_sql(q, t, hit)}
        <div style="display:grid;grid-template-columns:84px minmax(0,1fr);gap:4px 10px;margin-top:12px;font-size:12.5px">{kv}</div>
        <div style="margin-top:12px;padding-top:8px;border-top:1px solid {t["border"]};font-size:12.5px">
          {act('Open ' + opens, 'Enter')}{act('Run it', '⌘Enter')}{act('Rename…')}{act('Show all runs')}{act('Copy SQL', '⌘C')}
        </div>'''
runs_cell = lambda t, q, txt: f'<span style="display:inline-flex;vertical-align:middle;margin-right:8px">{strip(q["ticks"], t)}</span>{txt}'

# --- HistoryPalette: ⌘Y, nothing typed (light)
t = L
APP = dict(name='Approved refunds in the last 30 days', kind='r', tables='refunds, customers', note='was Refunds in the last 7 days',
    sql="select r.id, r.amount, r.created_at, c.full_name from refunds r join customers c on c.id = r.customer_id where r.created_at > now() - interval '30 days' and r.status = 'approved'",
    full=["select r.id, r.amount, r.created_at, c.full_name", "from refunds r", "join customers c on c.id = r.customer_id", "where r.created_at > now() - interval '30 days'", "  and r.status = 'approved';"],
    ticks=[(8,''),(9,''),(7,''),(10,''),(9,'l')], where='this tab')
OPEN = dict(name='Orders still open, by status', kind='r', sql="select status, count(*) from orders where status not in ('paid', 'cancelled') group by status", ticks=[(6,'l')], where='month_end.sql:12')
rows = (sect(t, 'In open tabs and files', '2') + qrow(t, APP, sel=True) + qrow(t, OPEN)
      + sect(t, 'Today', 'shop-pg, latest first') + qrow(t, dict(CLOSE, where='07:12')) + qrow(t, dict(REFPAY, where='07:05')) + qrow(t, dict(TOP2, where='06:58')) + qrow(t, dict(CNT, where='06:40'))
      + sect(t, 'Yesterday') + qrow(t, dict(name='Customers with more than two refunds', note='by Claude Code', kind='r', sql="select c.full_name, count(*) from refunds r join customers c on c.id = r.customer_id group by 1 having count(*) > 2", ticks=[(7,''),(8,'l')], where='yesterday')))
pv = preview(t, APP, 'Named by Jnana · query tab on shop-pg, line 1',
    [('Last run', '2 min ago, 112 rows in 58 ms'), ('Runs', runs_cell(t, APP, '5, under 2 names')), ('Was', 'Refunds in the last 7 days'), ('Tables', 'refunds, customers')], 'in its tab')
write('HistoryPalette.dc.html', doc('History palette, ⌘Y', palette(t, 'rgba(30,34,43,0.28)', '! Queries', '', 'Queries', 'Show Jnana’s reads ○', rows, pv, '', [
  ('Open tabs and files first', 'Queries you have open come first, then History by day. Each query is one row, however many times it ran; the strip on the right shows its runs.'),
  ('The SQL is always there', 'One line in the list, in full in the preview with its -- jnana: line. A query with no name shows its SQL first, as it does today.'),
  ('One Enter', 'Open goes to the query where it lives: its tab, or its file at the line. A run with no tab or file left opens in a new tab.')])))

# --- HistoryPaletteSearch: ⌘Y, typing (dark)
t = D
hit = 'refund'
CUST = dict(name='Customers with more than two refunds', note='by Claude Code', kind='r', tables='refunds, customers',
    sql="select c.full_name, count(*) from refunds r join customers c on c.id = r.customer_id group by 1 having count(*) > 2",
    full=["select c.full_name, count(*)", "from refunds r", "join customers c on c.id = r.customer_id", "group by 1", "having count(*) > 2;"], ticks=[(7,''),(8,'l')], where='Terminal 1, 07:31')
PAYR = dict(name='Refunded payments', kind='r', sql="select p.* from payments p where p.status = 'refunded' and p.updated_at > now() - interval '1 day'", ticks=[(6,''),(6,'l')], where='payments_checks.sql:12')
CLR = dict(name='Close refunded orders', kind='w', sql="update orders set status = 'closed' where id in (select order_id from refunds where status = 'approved')", ticks=[(11,'l')], where='Dec 2')
BIG = dict(name=None, kind='r', sql="select * from refunds where amount > 500", ticks=[(5,'l')], where='Nov 28')
OWN = dict(name=None, kind='r', sub='Your comment: daily check for support', sql="select * from payments where status = 'refunded' and checked = false", where='payments_checks.sql:30')
rows = (sect(t, 'Names', '4') + qrow(t, CUST, sel=True, hit=hit) + qrow(t, dict(APP, where='Query tab'), hit=hit) + qrow(t, PAYR, hit=hit) + qrow(t, CLR, hit=hit)
      + sect(t, 'Only in the SQL', '2') + qrow(t, OWN, hit=hit) + qrow(t, BIG, hit=hit))
pv = preview(t, CUST, 'Named by Claude Code · Terminal 1 on shop-pg', [('Last run', '07:31, 14 rows in 22 ms'), ('Runs', runs_cell(t, CUST, '2, both by Claude Code')), ('Why', 'You asked who refunds most often')], 'in a new tab', hit)
write('HistoryPaletteSearch.dc.html', doc('History palette search', palette(t, 'rgba(8,9,12,0.55)', '! Queries', 'refund', 'Queries', '6 matches', rows, pv, '', [
  ('Names first, then SQL', 'The match is marked in the name and in the SQL line, the same tint as everywhere. Queries that match only in their SQL come after.'),
  ('Old names still find it', 'A renamed query is found by any name it had. Its row says “was …”, with the name it had before.'),
  ('Agents’ queries too', 'A name an agent gave says “by Claude Code”. The preview adds the agent’s reason, under Why.')])))

# --- Search: ⌘K, All scope, typing (light): queries are one group among the others
t = L
rows = (sect(t, 'Named queries', '4 · ! shows all') + qrow(t, dict(APP, where='this tab'), sel=True, hit=hit) + qrow(t, PAYR, hit=hit) + qrow(t, dict(CUST, where='Terminal 1, 07:31'), hit=hit)
      + sect(t, 'Tables', '1') + orow(t, '▦', 'refunds', 'table in shop.public · 1,204 rows', hit)
      + sect(t, 'Files', '1') + orow(t, '▤', 'refund_audit.sql', '~/code/finance · 3 queries', hit)
      + sect(t, 'Actions', '1') + orow(t, '›', 'Copy refunds as CSV', 'Results', hit))
pv = preview(t, APP, 'Named by Jnana · query tab on shop-pg, line 1', [('Last run', '2 min ago, 112 rows in 58 ms'), ('Runs', runs_cell(t, APP, '5, under 2 names')), ('Was', 'Refunds in the last 7 days')], 'in its tab', hit)
write('Search.dc.html', doc('Find a query by name, ⌘K', palette(t, 'rgba(30,34,43,0.28)', '', 'refund', 'All', 'All prefixes ?', rows, pv, '', [
  ('A group in All', 'Typing in ⌘K finds named queries next to tables, files and actions. The group shows the best three; ! shows every query.'),
  ('The same row as ⌘Y', 'Ring or dot, the name over its SQL, where it lives on the right. Nothing about a query looks different in this palette.'),
  ('Enter goes to it', 'Its tab, or its file at the statement. ⌘Enter runs it there, so the run lands in that tab’s History.')])))
print('v2 palettes ok')
