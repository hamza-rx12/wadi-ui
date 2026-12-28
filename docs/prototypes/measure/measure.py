# start a client, let it settle, sample memory, wakeups, CPU, GPU memory
import subprocess,sys,time,os,re,signal
name=sys.argv[1]; settle=float(os.environ.get("SETTLE","4")); span=float(os.environ.get("SPAN","10"))
p=subprocess.Popen(sys.argv[2:],stdout=subprocess.DEVNULL,stderr=open(os.environ["XDG_RUNTIME_DIR"]+"/client.log","w"))
def tree(pid):
    out=[pid]
    for t in os.listdir(f"/proc/{pid}/task"):
        try: out+= [q for c in open(f"/proc/{pid}/task/{t}/children").read().split() for q in tree(int(c))]
        except OSError: pass
    return out
def mem(pids):
    r=dict(Pss=0,Rss=0,Priv=0)
    for q in pids:
        for l in open(f"/proc/{q}/smaps_rollup"):
            m=re.match(r"(Pss|Rss|Private_\w+): +(\d+)",l)
            if m: r["Priv" if m[1].startswith("Priv") else m[1]]+=int(m[2])/1024
    return r
def stat(pids):
    sw=cpu=0
    for q in pids:
        for t in os.listdir(f"/proc/{q}/task"):
            try:
                for l in open(f"/proc/{q}/task/{t}/status"):
                    if "ctxt" in l: sw+=int(l.split()[1])
                cpu+=int(open(f"/proc/{q}/task/{t}/schedstat").read().split()[0])
            except OSError: pass
    return sw,cpu/1e6
def gpu(pids):
    seen={}
    for q in pids:
        for f in os.listdir(f"/proc/{q}/fdinfo"):
            try: s=open(f"/proc/{q}/fdinfo/{f}").read()
            except OSError: continue
            i=re.search(r"drm-client-id:\s+(\d+)",s)
            if i: seen[i[1]]=sum(int(x) for x in re.findall(r"drm-total-(?:vram|gtt):\s+(\d+)",s))/1024
    return sum(seen.values())
time.sleep(settle)
if p.poll() is not None: print(name,"exited",p.returncode,open(os.environ["XDG_RUNTIME_DIR"]+"/client.log").read()[-600:]); sys.exit(1)
if os.environ.get("SHOT"): subprocess.run(["grim",os.environ["SHOT"]])
t=tree(p.pid);a=stat(t);time.sleep(span);b=stat(t);m=mem(t)
th=sum(len(os.listdir(f"/proc/{q}/task")) for q in t)
print(f"{name:<34} PSS {m['Pss']:6.1f}  private {m['Priv']:6.1f}  RSS {m['Rss']:6.1f} MiB  GPU {gpu(t):6.1f} MiB  threads {th:3}  switches/s {(b[0]-a[0])/span:6.1f}  CPU {(b[1]-a[1])/span:6.2f} ms/s",flush=True)
p.send_signal(signal.SIGTERM)
try:p.wait(3)
except subprocess.TimeoutExpired:p.kill()
