"""Run after build.bat --features ui-test. Use LGH_TEST_BIN for a separate test executable."""
from pathlib import Path
import sqlite3,os,subprocess,tempfile,concurrent.futures,sys
base=Path(tempfile.mkdtemp(prefix='layout-',dir='target')).resolve()
exe=Path(os.getenv("LGH_TEST_BIN","target/release/lgh-report-assistant.exe")).resolve()
assert b'LGH_UI_SMOKE' in exe.read_bytes()
demo=Path(sys.argv[1] if len(sys.argv)>1 else Path(__file__).resolve().parents[1] / 'releases' / 'v0.5.2' / 'demo.sqlite').resolve()
assert demo.is_file()
with sqlite3.connect(demo.as_uri()+'?mode=ro', uri=True) as db:
    expected_pens = db.execute('select count(*) from tags').fetchone()[0]
assert 1 <= expected_pens <= 16
print(base, expected_pens, 'pens')
def run(scale):
    out=base/str(scale)
    out.mkdir()
    env={**os.environ,'LOCALAPPDATA':str(out),'SLINT_SCALE_FACTOR':str(scale),'LGH_UI_SMOKE':'1'}
    subprocess.run([exe,'--layout-test',demo],check=True,env=env,timeout=90)
    log=(out/'LGH_Report_Assistant'/'smoke.log').read_text(encoding='utf8')
    nav=[s.split() for s in log.splitlines() if s.startswith('NAV ')]
    problems=[]
    for mode in range(6):
        rows=[r for r in nav if r[1]==str(mode)]
        seq=''.join(r[3] for r in rows)
        sizes=set(tuple(r[4:6]) for r in rows)
        plots=set(tuple(r[6:8]) for r in rows if r[3]=='0')
        flags=set(tuple(r[8:10]) for r in rows)
        for r in rows:
            if r[3] == '0':
                assert int(r[10]) >= 0, ('trend controls overlap status bar', scale, r)
                assert int(r[11]) == expected_pens, ('missing curves', scale, r)
                assert int(r[7]) >= 112, ('plot too short', scale, r)
        print(scale,mode,seq,sizes,plots,flags)
        if seq!='010203041213142324340' or len(sizes)!=1 or len(plots)!=1 or len(flags)!=1:problems.append(mode)
    assert not problems,problems
    assert nav[21][4:8]==nav[63][4:8]==nav[105][4:8]
    assert nav[42][8]=='true' and nav[84][9]=='true'
with concurrent.futures.ThreadPoolExecutor(3) as pool:list(pool.map(run,[1,1.25,1.5]))
