"""Four stacked heads in turn, in one session on one machine. args: rounds"""
import subprocess,sys,os,shutil
ALL="curve --sizes 1000,20000 --threads 1,0 --solvers order_free --ticks 50 --repeats 5".split()
SLEEPY="curve --scenes pile,strewn,sparse --sizes 5000,50000 --threads 1,0 --solvers order_free --ticks 30 --repeats 3".split()
PROFILE="profile --sizes 20000 --threads 1,0 --ticks 20 --repeats 3".split()
PILE='curve --scenes pile --sizes 50000 --threads 0 --solvers order_free --ticks 30 --repeats 3'.split()
SLIDE='curve --scenes slide --sizes 1000 --threads 0 --solvers order_free --ticks 50 --repeats 9'.split()
src={'93':'.bench-ab/s93','103':'.bench-ab/s103','105':'.bench-ab/s105','107':'.'}
exe={}
for k,d in src.items():
    if k!='107' and os.path.exists('Cargo.lock'): shutil.copy('Cargo.lock',d+'/Cargo.lock')
    t=os.path.abspath('.bench-ab/t'+k); env=dict(os.environ,CARGO_TARGET_DIR=t,CARGO_BUILD_BUILD_DIR=t+'/b')
    subprocess.run(['cargo','build','--release','--manifest-path',d+'/Cargo.toml','-p','latch_core','--example','physics_bench','--features','tick_profile'],env=env,check=True)
    exe[k]=t+'/release/examples/physics_bench'+('.exe' if os.name=='nt' else '')
def go(k,name,a):
    print('@@@ BEGIN %s-%s'%(k,name),flush=True)
    r=subprocess.run([exe[k]]+a,stdout=subprocess.PIPE,stderr=subprocess.STDOUT); sys.stdout.write(r.stdout.decode('utf-8','replace')); print('@@@ END %s-%s exit %d'%(k,name,r.returncode),flush=True)
for part in sys.argv[1:]:
    kind,n=part.split(':')
    for k in (list(src) if int(n)%2 else list(src)[::-1]): go(k,kind+'-'+n,{'all':ALL,'sleepy':SLEEPY,'profile':PROFILE,'pile':PILE,'slide':SLIDE}[kind])
