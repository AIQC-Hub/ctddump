import sys; sys.path.insert(0,'../m2')
import polars as pl, numpy as np
from proto2 import groups, synth
rng=np.random.default_rng(11)
P,T,S,PC,PN,KIND=[],[],[],[],[],[]
def add(pc,pn,p,t,s,kind):
    P.append(p.astype(np.float32));T.append(t.astype(np.float32));S.append(s.astype(np.float32))
    PC.append(np.full(len(p),pc,dtype=object));PN.append(np.full(len(p),pn,dtype=np.uint32));KIND.append(kind)
meta=[]
for i,(key,p,t,s) in enumerate(groups(pl.read_parquet('../m2/singles.parquet'))):
    if i%4: continue
    ok=np.isfinite(t)&np.isfinite(s); p,t,s=p[ok],t[ok],s[ok]
    if len(p)<20: continue
    for kind in ('r1','r2','r3','k3','k4','k5','q3','q4','q5'):
        for d in (0.02,0.05,0.1):
            mp,mt,ms=synth(p,t,s,kind,d,rng)
            pc=f'{key[0]}|{key[1]}|{key[2]}|{kind}|{d}'
            add(pc,1,p,t,s,'single'); add(pc,2,p,t,s,'single'); add(pc,3,mp,mt,ms,f'{kind}_{d}')
            meta.append((pc,key[0],kind,d))
df=pl.DataFrame({'platform_code':np.concatenate(PC),'profile_no':np.concatenate(PN),'pres':np.concatenate(P),'temp':np.concatenate(T),'psal':np.concatenate(S)})
df=df.with_columns(pl.int_range(1,pl.len()+1).over('platform_code','profile_no').cast(pl.UInt32).alias('observation_no'),pl.lit('SYNTH').alias('filename'))
df.write_parquet('synth.parquet',row_group_size=200_000)
pl.DataFrame(meta,schema=['platform_code','stem','kind','d'],orient='row').write_parquet('synth_meta.parquet')
print(df.height, len(meta))
