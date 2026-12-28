# package power, client and compositor CPU for CPU/GPU drawing at several sizes; interleaved rounds
import subprocess,time,glob,os,statistics as st,sys
H=glob.glob("/sys/class/drm/card1/device/hwmon/hwmon*/power1_average")[0]
sway=int(subprocess.check_output(["pgrep","-n","-x","sway"]))
def cpu(p):
    try: return sum(int(open(f"/proc/{p}/task/{t}/schedstat").read().split()[0]) for t in os.listdir(f"/proc/{p}/task"))/1e6
    except OSError: return 0
T={"idle":None}
for k,sz in (("panel",("420 120","900 600","2880 800","2880 1800")),("cards",("900 600","1440 900","2880 800"))):
    for z in sz:
        for m in ("cpu","gpu"): T[f"{k} {z.replace(' ','x')} {m}"]=f"{z} {m} {k} cont 5.7 0"
for n,a in (("burst cpu","900 600 cpu panel burst"),("burst gpu, kept open","900 600 gpu panel burst"),("burst gpu, reopened","900 600 gpu panel reopen"),("small change: redraw all","2880 1800 cpu spotfull cont"),("small change: damage all","2880 1800 cpu spotdamage cont"),("small change: damage it","2880 1800 cpu spot cont")): T[n]=a+" 5.7 0"
R={k:[] for k in T}
for r in range(int(sys.argv[1])):
    for k in (list(T) if r%2==0 else list(T)[::-1]):
        p=T[k] and subprocess.Popen([os.environ["PAINTERS"],*T[k].split()],stdout=subprocess.PIPE,text=True); time.sleep(1.4)
        a=cpu(sway),(cpu(p.pid) if p else 0),time.time(); w=[]
        while time.time()-a[2]<4: w.append(int(open(H).read())/1e6); time.sleep(.1)
        dt=time.time()-a[2]; c=(cpu(p.pid)-a[1])/dt if p else 0; s=(cpu(sway)-a[0])/dt
        o=p.communicate()[0].split() if p else ["0","0"]; R[k].append((st.mean(w),c,s,float(o[0]),float(o[1]))); time.sleep(.4)
b=st.median(x[0] for x in R["idle"])
for k,v in R.items():
    w=[x[0] for x in v]; m=[st.median(x[i] for x in v) for i in range(5)]
    print(f"{k:<26} over idle {m[0]-b:+5.2f} W (range {min(w)-b:+.2f} to {max(w)-b:+.2f}) | client CPU {m[1]:6.1f}  compositor CPU {m[2]:5.1f} ms/s | {m[3]:5.1f} fps  open {m[4]:4.0f} ms",flush=True)
print("idle",b)
