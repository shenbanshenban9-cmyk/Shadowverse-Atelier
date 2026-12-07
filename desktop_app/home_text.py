"""Selective home click subtitles stored in the shared master text table."""
from pathlib import Path
import re


def values(w,data,identifier):
    prefix='HomeIllustMessageText_dx_home_'+str(int(identifier))+'_'
    return {key[len(prefix):]:value for key,value in w.game_data.table(data,'MasterTextLabel')
            if key.startswith(prefix) and key[len(prefix):].isdigit()}


def apply(w,data,identifier,changes):
    if not isinstance(changes,dict) or any(not isinstance(k,str) or not re.fullmatch(r'\d+',k)
           or not isinstance(v,str) or len(v)>4096 for k,v in changes.items()):
        raise ValueError('无效的主界面点击台词配置')
    prefix='HomeIllustMessageText_dx_home_'+str(int(identifier))+'_'
    rows=w.game_data.table(data,'MasterTextLabel');wanted={prefix+k:v for k,v in changes.items()}
    found=set();dirty=False
    for row in rows:
        if row[0] in wanted:
            found.add(row[0]);dirty|=row[1]!=wanted[row[0]];row[1]=wanted[row[0]]
    if found!=set(wanted):raise ValueError('游戏版本中的主界面点击台词记录已变化，请重新替换')
    return w.game_data.write_text_labels(data,rows) if dirty else data


def backup(w,identifier):
    cfg=w.settings();filename=w.assets[w.MASTER][0].name
    roots=w.backup_roots()
    copies=[Path(root)/('主界面-'+str(identifier))/filename for root in roots]
    legacy=min((p for p in copies if p.is_file()),key=lambda p:p.stat().st_mtime_ns,default=None)
    if legacy:
        from master_edits import baseline
        return baseline(w) or legacy
    return None


def prepare(w,identifier,donor,restore=False):
    file=w.assets[w.MASTER][0];current=file.read_bytes()
    baseline=backup(w,identifier)
    if restore:
        if baseline is None:return None
        changes=values(w,baseline.read_bytes(),identifier)
    else:
        source=w.prior_backup(file) or file
        original=source.read_bytes()
        # Donors are always read from original text, so chained swaps stay stable.
        source_values=values(w,original,donor) if donor is not None else {}
        changes={key:source_values.get(key,'') for key in values(w,current,identifier)}
    updated=apply(w,current,identifier,changes)
    if updated==current:return None
    return file,updated,baseline or file
