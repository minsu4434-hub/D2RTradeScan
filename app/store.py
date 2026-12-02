from contextlib import contextmanager, closing
from dataclasses import asdict, replace
from datetime import date, datetime, timedelta, timezone
import json
import logging
import os
from pathlib import Path
import sqlite3
from statistics import median

DEFAULT = {'site_gap':3, 'gap':2, 'ttl':10, 'ko':True, 'en':True, 'log_days':30, 'name_display':'both', 'traderie_enabled':False}
SCHEMA = '''
CREATE TABLE IF NOT EXISTS setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS runs (id INTEGER PRIMARY KEY, time TEXT NOT NULL, query TEXT NOT NULL, count INTEGER NOT NULL, statuses TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS price_snapshot (
 run_id INTEGER NOT NULL, item_key TEXT NOT NULL, variant TEXT NOT NULL, time TEXT NOT NULL, day TEXT NOT NULL,
 site TEXT NOT NULL, listing_id TEXT NOT NULL, season TEXT NOT NULL, mode TEXT NOT NULL,
 side TEXT NOT NULL, platform TEXT NOT NULL, edition TEXT NOT NULL, currency TEXT NOT NULL,
 source TEXT NOT NULL, price_raw TEXT NOT NULL, price REAL NOT NULL, PRIMARY KEY(run_id,item_key,site,listing_id,source)
);
CREATE TABLE IF NOT EXISTS cache (key TEXT PRIMARY KEY, time TEXT NOT NULL, data TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS snapshots_period ON price_snapshot(item_key, day, season, mode);
CREATE TABLE IF NOT EXISTS traderie_terms (
 item_key TEXT NOT NULL, variant TEXT NOT NULL, observed TEXT NOT NULL, day TEXT NOT NULL, listing_id TEXT NOT NULL,
 season TEXT NOT NULL, mode TEXT NOT NULL, side TEXT NOT NULL, platform TEXT NOT NULL, edition TEXT NOT NULL,
 completed INTEGER NOT NULL, quantity INTEGER, terms TEXT NOT NULL,
 UNIQUE (item_key,variant,day,listing_id,season,mode,side,platform,edition,completed,terms)
);
'''


def utc():
    return datetime.now(timezone.utc).isoformat(timespec='seconds')


def j(x):
    return json.dumps(x,ensure_ascii=False,separators=(',',':'), allow_nan=False)


class Median:
    def __init__(self):self.v=[]
    def step(self,x):self.v.append(x)
    def finalize(self):return median(self.v) if self.v else None


def variant(item):
    from model import compact
    return ' · '.join(v for v in (compact(item.base) if item.kind in ('runeword','base') else '', f'{item.sockets}홈' if item.sockets else '', '무형' if item.ethereal else '', '고급' if item.superior else '', f'{item.quantity}개' if item.kind=='rune' and item.quantity else '', str(item.options) if item.kind=='charm' and item.options else '') if v)


def listing_variant(item, listing):
    """Derive variant string from the actual listing's own base/options, never copying the searched item's traits."""
    from model import compact
    from game_data import load_game
    opts = listing.options or {}
    base_txt = ''
    if item.kind in ('runeword', 'base') and listing.base:
        raw_base = listing.base.split('/')[0].strip()
        game = load_game()
        bcode = game.base_code(raw_base)
        base_txt = compact(game.all_bases[bcode][1]) if bcode and bcode in game.all_bases else compact(raw_base)
    socks = int(opts['sockets']) if isinstance(opts.get('sockets'), (int, float)) and int(opts['sockets']) > 0 else 0
    eth = opts.get('ethereal') in (1, True)
    sup = opts.get('superior') in (1, True)
    qty = listing.quantity if item.kind == 'rune' and listing.quantity else None
    return ' · '.join(v for v in (base_txt, f'{socks}홈' if socks else '', '무형' if eth else '', '고급' if sup else '', f'{qty}개' if qty else '') if v)


def _local_day_from_iso(stamp_text):
    """Parse an ISO timestamp (preserving Z / offset) and return local calendar YYYY-MM-DD, or None."""
    if not stamp_text:
        return None
    s = str(stamp_text).strip().replace(' ', 'T')
    if s.endswith('Z'):
        s = s[:-1] + '+00:00'
    try:
        dt = datetime.fromisoformat(s)
        return (dt.astimezone() if dt.tzinfo else dt).date().isoformat()
    except ValueError:
        if len(s) >= 10 and s[4] == '-' and s[7] == '-':
            return s[:10]
        return None


def prune_logs(home,days,today=None):
    if days not in (7,30,90):return
    start=(today or date.today())-timedelta(days=days-1)
    for path in (home/'logs').glob('app-????????.log'):
        try:
            stamp=path.stem[4:]
            if not stamp.isascii() or not stamp.isdecimal() or path.is_symlink() or not path.is_file():continue
            if date(int(stamp[:4]),int(stamp[4:6]),int(stamp[6:]))<start:path.unlink()
        except ValueError:continue
        except OSError:logging.getLogger('d2r').warning('old log cleanup failed')


def log_setup(home,days=30):
    folder = home / 'logs'
    folder.mkdir(parents=True,exist_ok=True)
    logger = logging.getLogger('d2r')
    if not logger.handlers:
        file = logging.FileHandler(folder / f'app-{date.today():%Y%m%d}.log',encoding='utf-8')
        file.setFormatter(logging.Formatter('%(asctime)s %(message)s'))
        logger.addHandler(file)
        logger.setLevel(logging.INFO)
    prune_logs(home,days)
    return logger


class Store:
    def __init__(self, home=None):
        self.home = Path(home or os.environ.get('D2R_DATA') or Path(os.environ['LOCALAPPDATA']) / 'D2RTradeScan')
        self.home.mkdir(parents=True, exist_ok=True)
        self.path = self.home / 'data.db'
        with self.db() as db:
            db.executescript(SCHEMA)
            row = db.execute("SELECT sql FROM sqlite_master WHERE type='table' AND name='price_snapshot'").fetchone()
            if row and row[0] and 'PRIMARY KEY(run_id,site,listing_id,source)' in row[0].replace(' ', ''):
                db.executescript('''
                    CREATE TABLE price_snapshot_new (
                     run_id INTEGER NOT NULL, item_key TEXT NOT NULL, variant TEXT NOT NULL, time TEXT NOT NULL, day TEXT NOT NULL,
                     site TEXT NOT NULL, listing_id TEXT NOT NULL, season TEXT NOT NULL, mode TEXT NOT NULL,
                     side TEXT NOT NULL, platform TEXT NOT NULL, edition TEXT NOT NULL, currency TEXT NOT NULL,
                     source TEXT NOT NULL, price_raw TEXT NOT NULL, price REAL NOT NULL, PRIMARY KEY(run_id,item_key,site,listing_id,source)
                    );
                    INSERT OR IGNORE INTO price_snapshot_new SELECT * FROM price_snapshot;
                    DROP TABLE price_snapshot;
                    ALTER TABLE price_snapshot_new RENAME TO price_snapshot;
                    CREATE INDEX IF NOT EXISTS snapshots_period ON price_snapshot(item_key, day, season, mode);
                ''')

    @contextmanager
    def db(self):
        with closing(sqlite3.connect(self.path,timeout=8)) as db, db:
            db.row_factory = sqlite3.Row
            db.create_aggregate('median',1,Median)
            yield db

    def settings(self):
        with self.db() as db:
            return DEFAULT | {r[0]:json.loads(r[1]) for r in db.execute('SELECT key,value FROM setting')}

    def save_settings(self, data):
        with self.db() as db:
            db.executemany('INSERT OR REPLACE INTO setting VALUES (?,?)', [(k,j(v)) for k,v in data.items()])

    def cache(self, key):
        with self.db() as db:
            r = db.execute('SELECT time,data FROM cache WHERE key=?',(key,)).fetchone()
        return (r[0],json.loads(r[1])) if r else (None,None)

    def cache_put(self, key, stamp, data):
        with self.db() as db:
            db.execute('INSERT OR REPLACE INTO cache VALUES(?,?,?)',(key,stamp,j(data)))
            db.execute('DELETE FROM cache WHERE time<?',((datetime.now(timezone.utc)-timedelta(hours=24)).isoformat(),))

    def clear_cache(self):
        with self.db() as db:
            db.execute('DELETE FROM cache')

    def record(self, q, rows, statuses, timestamp=None):
        stamp = timestamp or utc()
        q_data = asdict(q)
        q_data['item']['raw']=''  # raw OCR may contain UI text unrelated to a trade
        with self.db() as db:
            cid = db.execute('INSERT INTO runs(time,query,count,statuses) VALUES (?,?,?,?)',(stamp,j(q_data),len(rows),j(statuses))).lastrowid
            points=[]; traderie=[]
            for r in rows:
                if r.site=='traderie':
                    if r.price_raw:
                        observed=r.observed or stamp
                        day=datetime.fromisoformat(observed).astimezone().date().isoformat()
                        item = q.item
                        if item.kind in ('base','runeword'):
                            item = replace(item,base=r.base,sockets=r.options.get('sockets',0),
                                           ethereal=r.options.get('ethereal')==1,superior=r.options.get('superior')==1)
                        traderie.append((q.item.key,variant(item),observed,day,r.id,r.season,r.mode,r.side,r.platform,r.edition,int(r.completed),r.quantity,r.price_raw))
                    continue  # Rune baskets and completed listing terms are not a numeric settlement price.
                if r.price is None: continue
                if r.completed:
                    # Only plot completed trades on their real trade completion date when known.
                    day = _local_day_from_iso(r.observed) or _local_day_from_iso(r.posted)
                    if not day:
                        continue
                    observed = r.observed or r.posted or stamp
                else:
                    # Cache reuse is not a fresh quote. Retain original price observation date.
                    observed = r.observed or stamp
                    day = _local_day_from_iso(observed) or datetime.fromisoformat(stamp).astimezone().date().isoformat()
                points.append((cid,q.item.key,listing_variant(q.item,r),observed,day,r.site,r.id,r.season,r.mode,r.side,r.platform,r.edition,r.currency,'site' if r.completed else 'local',r.price_raw,r.price))
            db.executemany('INSERT OR IGNORE INTO price_snapshot VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',points)
            db.executemany('INSERT OR IGNORE INTO traderie_terms VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)',traderie)
        return cid

    def record_completed(self, item, rows, timestamp=None):
        """Persist real site completed-trade records into price_snapshot (source='site') without adding a search run."""
        stamp = timestamp or utc()
        points = []
        for r in rows:
            if r.price is None or r.site == 'traderie':
                continue
            # Require a real completion timestamp (r.observed carries endDate ISO from parse_cube_api_items)
            day = _local_day_from_iso(r.observed)
            if not day:
                continue
            points.append((0, item.key, listing_variant(item, r), r.observed, day, r.site, r.id, r.season, r.mode, r.side, r.platform, r.edition, r.currency, 'site', r.price_raw, r.price))
        with self.db() as db:
            db.executemany('INSERT OR IGNORE INTO price_snapshot VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)', points)
        self.cache_put('completed:v1:' + item.key, stamp, [asdict(r) for r in rows])

    def runs(self):
        with self.db() as db:
            return [(r['id'],r['time'],json.loads(r['query']),r['count']) for r in db.execute('SELECT id,time,query,count FROM runs ORDER BY id DESC LIMIT 500')]

    def delete_runs(self, ids=None):
        with self.db() as db:
            if ids is None: db.execute('DELETE FROM runs')
            else: db.executemany('DELETE FROM runs WHERE id=?',[(i,) for i in ids])

    def history(self, item_key, days, sources, season='all', mode='all', today=None):
        if not sources: return []
        start=( (today or date.today())-timedelta(days=days-1)).isoformat()
        # Avoid inflating daily samples for repeated searches/cached listings.
        sql='''WITH unique_obs AS (
          SELECT DISTINCT day,site,listing_id,season,mode,side,platform,edition,currency,source,variant,price
          FROM price_snapshot WHERE item_key=? AND day>=? AND source IN ('''+','.join('?' for _ in sources)+''')
            AND (?='all' OR season=?) AND (?='all' OR mode=?))
          SELECT day,site,season,mode,side,platform,edition,currency,source,variant,MEDIAN(price) median,AVG(price) avg,MIN(price) min,MAX(price) max,COUNT(*) n
          FROM unique_obs GROUP BY day,site,season,mode,side,platform,edition,currency,source,variant
          ORDER BY day DESC,site,season,mode,currency'''
        with self.db() as db:
            return [dict(r) for r in db.execute(sql,(item_key,start,*sources,season,season,mode,mode))]

    def backup(self, dst):
        if Path(dst).resolve()==self.path.resolve(): raise ValueError('원본과 다른 파일을 선택해 주세요.')
        with self.db() as source, closing(sqlite3.connect(dst)) as dest:
            source.backup(dest)

    def traderie_history(self,item_key,days,sources,season='all',mode='all',today=None):
        start=((today or date.today())-timedelta(days=days-1)).isoformat()
        with self.db() as db:
            sql='''SELECT * FROM traderie_terms WHERE item_key=? AND day>=? AND (?='all' OR season=?)
                  AND (?='all' OR mode=?) AND ((completed=0 AND ?) OR (completed=1 AND ?))
                  ORDER BY observed DESC, listing_id LIMIT 500'''
            return [dict(r) for r in db.execute(sql,(item_key,start,season,season,mode,mode,'local' in sources,'site' in sources))]
