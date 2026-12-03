import polars as pl, numpy as np, sys
from numpy.lib.stride_tricks import sliding_window_view as swv

def resolution(x):
    u=np.unique(np.round(x,6))
    if len(u)<2: return 1e-4
    return max(round(float(np.min(np.diff(u))),4),1e-4)

def trend(x, w, kind):
    n=len(x); h=w//2
    if n < w: 
        return np.full(n, {'mean':np.mean,'median':np.median,'mid':lambda v:(v.max()+v.min())/2}[kind](x))
    pad=np.concatenate([np.full(h,np.nan),x,np.full(h,np.nan)])
    v=swv(pad,w)
    if kind=='mean': return np.nanmean(v,axis=1)
    if kind=='median': return np.nanmedian(v,axis=1)
    return (np.nanmax(v,axis=1)+np.nanmin(v,axis=1))/2

def branch_off(p,x,b):
    off=np.full(len(x),np.nan)
    for side in (True,False):
        k=np.flatnonzero(b==side)
        if len(k)<3: continue
        i0,i1,i2=k[:-2],k[1:-1],k[2:]
        sp=p[i2]-p[i0]
        w=np.where(np.abs(sp)>1e-9,(p[i1]-p[i0])/np.where(np.abs(sp)>1e-9,sp,1),0.5).clip(0,1)
        off[i1]=x[i1]-(x[i0]*(1-w)+x[i2]*w)
    return off

def branches(p,x,kind='mean',w=7,W=40,step=10,minn=15):
    """best window: returns (sep, ratio, switch, start) of the window with the lowest ratio among those that have sep>0"""
    n=len(x)
    if n<minn: return None
    e=x-trend(x,w,kind)
    b=e>0
    off=np.abs(branch_off(p,x,b))
    sw=np.concatenate([[False],b[1:]!=b[:-1]])
    starts=[0] if n<=W else list(range(0,n-W+1,step))+([n-W] if (n-W)%step else [])
    best=None
    for s in starts:
        sl=slice(s,min(n,s+W))
        bb=b[sl]; ee=e[sl]
        if bb.sum()<3 or (~bb).sum()<3: continue
        sep=np.median(ee[bb])-np.median(ee[~bb])
        o=off[sl]; o=o[np.isfinite(o)]
        if len(o)<4 or sep<=0: continue
        r=np.median(o)/sep
        swr=sw[sl][1:].mean()
        cand=(sep,r,swr,s)
        if best is None or r<best[1]: best=cand
    return best

def gaps(p, W=20):
    dp=np.diff(p)
    if len(dp)<W: 
        return (np.std(dp)/np.mean(dp)) if len(dp)>2 and np.mean(dp)>0 else np.nan
    v=swv(dp,W)[::W//2]
    m=v.mean(axis=1); s=v.std(axis=1)
    c=np.where(m>0,s/np.where(m>0,m,1),np.nan)
    return float(np.nanmedian(c))

def measure_profile(p,t,s):
    rec={}
    rec['n']=len(p)
    span=p.max()-p.min() if len(p) else 0
    rec['dens']=(len(p)-1)/span if span>0 else np.nan
    rec['lcv']=gaps(p)
    for v,x in (('t',t),('s',s)):
        ok=np.isfinite(x)&np.isfinite(p)
        xx=x[ok]; pp=p[ok]
        rec[v+'_res']=resolution(xx) if len(xx) else np.nan
        for kind in ('mean','median','mid'):
            r=branches(pp,xx,kind)
            rec[f'{v}_{kind}_sep'],rec[f'{v}_{kind}_r'],rec[f'{v}_{kind}_sw']=(r[0],r[1],r[2]) if r else (np.nan,np.nan,np.nan)
    return rec

def groups(df):
    df=df.sort('stem','platform_code','profile_no','observation_no')
    for key,g in df.group_by(['stem','platform_code','profile_no'],maintain_order=True):
        g=g.filter(pl.col('pres').is_finite())
        yield key, g['pres'].cast(pl.Float64).to_numpy(), g['temp'].cast(pl.Float64).to_numpy(), g['psal'].cast(pl.Float64).to_numpy()

def pres_res(p):
    u=np.unique(np.round(p,3)); d=np.diff(u)
    d=d[d>0]
    return max(float(d.min()),0.01) if len(d) else 0.1

def synth(p,t,s,kind,d,rng):
    """merged profiles built from one single: kind ('r1','r2','r3' ratio, or 'k3','k4','k5' passes binned)"""
    dpm=np.median(np.diff(p)) if len(p)>1 else 1.0
    ok=np.isfinite(t)&np.isfinite(s)
    p,t,s=p[ok],t[ok],s[ok]
    def at(pq): return np.interp(pq,p,t),np.interp(pq,p,s)
    P=[p];T=[t];S=[s]
    if kind[0]=='r':
        k=int(kind[1])
        q=p[::k]+dpm/2  # the second pass: every k-th level, half a level off the first
        q=q[q<=p.max()]
        tq,sq=at(q); P.append(q);T.append(tq+d);S.append(sq+d)
    else:
        K=int(kind[1]); res=pres_res(p) if kind[0]=='k' else 0.1
        P=[];T=[];S=[]
        offs=rng.permutation(np.linspace(0,d,K))
        for j in range(K):
            q=p+dpm*(rng.uniform() if j else 0.0) + rng.normal(0,dpm*0.1,len(p))  # each pass at its own phase
            q=np.round(q/res)*res
            q=q[(q>=p.min())&(q<=p.max())]
            tq,sq=at(q); P.append(q);T.append(tq+offs[j]);S.append(sq+offs[j])
    P=np.concatenate(P);T=np.concatenate(T);S=np.concatenate(S)
    o=np.argsort(P,kind='stable')
    return P[o],T[o],S[o]

if __name__=='__main__':
    rows=[]
    lab=pl.read_csv('/scratch/workspace/nrtqc-diff/docs/handoff_ctddump_review_labels.tsv',separator='\t',quote_char=None,infer_schema_length=0)
    L={(r['ctddump_stem'],r['platform_code'],int(r['profile_no'])):r['label'] for r in lab.iter_rows(named=True)}
    for key,p,t,s in groups(pl.read_parquet('labelled.parquet')):
        r=measure_profile(p,t,s); r.update(stem=key[0],pc=key[1],pn=key[2],set='label',label=L.get(key,'M*')); rows.append(r)
    print('labels done',file=sys.stderr,flush=True)
    rng=np.random.default_rng(11)
    sd=pl.read_parquet('singles.parquet')
    for i,(key,p,t,s) in enumerate(groups(sd)):
        r=measure_profile(p,t,s); r.update(stem=key[0],pc=key[1],pn=key[2],set='single',label='single'); rows.append(r)
        if i%4==0:  # synthetic merges from every 4th single
            for kind in ('r1','r2','r3','k3','k4','k5'):
                for d in (0.02,0.05,0.1):
                    P,T,S=synth(p,t,s,kind,d,rng)
                    if len(P)<15: continue
                    r=measure_profile(P,T,S); r.update(stem=key[0],pc=key[1],pn=key[2],set='syn',label=f'{kind}_{d}'); r['src_dens']=(len(p)-1)/(p.max()-p.min()) if p.max()>p.min() else np.nan; rows.append(r)
        if i%500==0: print(i,file=sys.stderr,flush=True)
    pl.DataFrame(rows,infer_schema_length=None).write_parquet('m2.parquet')
