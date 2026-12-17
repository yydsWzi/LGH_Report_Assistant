r"""Build .\build.bat --features ui-test before running from the source directory.
python tests/native.py [--large]
python tests/native.py --history D:\Plant\History --request D:\test\window.txt [--project D:\Plant\Project]
The optional real case reads only the supplied paths and runs one trend query.
"""
import argparse,csv,datetime as dt,json,math,os,shutil,struct,subprocess,tempfile
from pathlib import Path
tags=['PUMP_A_FLOW','PUMP_B_FLOW','PUMP_SET']
def block(name, pairs):
    b=bytearray(704)
    struct.pack_into('<II8x40s',b,0,0x11bbc,len(pairs),name.encode())
    for i,(ts,value) in enumerate(pairs):
        struct.pack_into('<Qd',b,248+i*16,ts,value)
    return b

def generate(root):
    first=dt.datetime(2026,9,1,23,50,tzinfo=dt.timezone(dt.timedelta(hours=8)))
    base=(int(first.timestamp())+11644473600)*10_000_000
    for j in [0,1]:
        with (root/f'26090{j+1}00.lgh').open('wb') as f:
            f.write(bytes(704*8))
            for tag in tags:
                values=[]
                for i in range(j*600,(j+1)*600):
                    if tag==tags[0]:
                        v=95 if i==604 else round(50+12*math.sin(i/65)+3*math.cos(i/10)+8*math.sin(i/140),3)
                    elif tag==tags[1]:
                        v=round(42+9*math.sin(i/84+1.1)+5*math.cos(i/16),3)
                    else:
                        if i%10:continue
                        v=55
                    values.append((base+i*10_000_000,v))
                for i in range(0,len(values),28):
                    f.write(block(tag,values[i:i+28]))

args=argparse.ArgumentParser()
args.add_argument('--large',action='store_true')
args.add_argument('--history',type=Path)
args.add_argument('--project',type=Path)
args.add_argument('--request',type=Path)
opt=args.parse_args()
if bool(opt.history)!=bool(opt.request):
    args.error('--history requires --request and vice versa')
base=Path(tempfile.mkdtemp(prefix='smoke-',dir='target')).resolve()
print('Test output',base)
exe=base/'trend.exe'
args_path=Path(os.environ.get('LGH_TEST_BIN','target/release/lgh-report-assistant.exe'))
shutil.copyfile(args_path,exe)
if b'LGH_UI_SMOKE' not in exe.read_bytes():
    raise SystemExit('Rebuild with --features ui-test')
def check(mode):
    root=base/mode/'LGH_Report_Assistant'
    root.mkdir(parents=True)
    pts=root/'request.txt'
    if mode=='field':
        pts=opt.request.resolve()
        hist=opt.history.resolve()
    else:
        generate(root)
        hist=root
        pts.write_text('@START=1788277800\n@LENGTH=1199\n'+'\n'.join(tags)+'\nEND\n')
    conf=dict(history_directory=str(hist),runtime_point_file=str(pts),dataset_directory=str(root/'data'),
              project_directory=str(opt.project.resolve()) if mode=='field' and opt.project else '')
    (root/'config.toml').write_text('\n'.join(k+' = '+json.dumps(v,ensure_ascii=False) for k,v in conf.items()),encoding='utf8')
    large_file=root/'26090100.lgh'
    try:
        if mode=='large':
            with large_file.open('wb') as f:
                f.write(bytes(704*8))
                t=(1788277800+11644473600)*10_000_000
                wave=block(tags[0],[(t+i*10_000_000,float(i)) for i in range(28)])*4096
                for _ in range(420):f.write(wave)
        args=[] if mode=='cross' else ['--large']
        subprocess.run([exe,*args],env={**os.environ,'LOCALAPPDATA':str(root.parent),'LGH_UI_SMOKE':'1'},timeout=600,check=True)
        log=(root/'smoke.log').read_text(encoding='utf8')
        print(mode,log.splitlines()[0])
        assert '提示   ·' not in log and '查询完成' in log,log
        if mode=='large':
            assert str(420*4096*28+600) in log
        if mode=='cross':
            assert '已导出 360 行' in log and '18 条样本' in log and '95 51.653618' in log
            with next((root/'data').glob('*.csv')).open(encoding='utf-8-sig') as f:
                rows=list(csv.reader(f))
            assert len(rows)==361 and all(float(x[2])==55 for x in rows[-120:])
    finally:
        if mode=='large':large_file.unlink(missing_ok=True)
def about():
    import re
    root=base/'about'/'LGH_Report_Assistant'
    root.mkdir(parents=True)
    demo=next((base/'cross'/'LGH_Report_Assistant'/'data').glob('*.sqlite'))
    subprocess.run([exe,'--about-test',demo],env={**os.environ,'LOCALAPPDATA':str(root.parent),'LGH_UI_SMOKE':'1'},timeout=60,check=True)
    log=(root/'smoke.log').read_text(encoding='utf8')
    tabs=re.findall(r'^[0-8] (\d) ',log,re.M)
    assert tabs==list('040043440'),tabs
    dims=re.findall(r'width: (\d+), height: (\d+) .*plot (\d+) (\d+)',log)
    assert len(dims)==9 and dims[0]==dims[2] and dims[0][:2]==dims[1][:2],dims
    assert dims[3]==dims[8] and all(d[:2]==dims[3][:2] for d in dims[4:7]),dims
    print('About navigation, trend restoration and fullscreen OK',dims)
check('cross')
about()
if opt.large:check('large')
if opt.history:check('field')
