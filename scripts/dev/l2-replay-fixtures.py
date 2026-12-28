# Replay fixtures for the L2 port (src/meeting/diarization/l2.rs, ignored test
# `l2_replay_matches_reference`): for each public E0-E2 file, the Sortformer
# segments and ECAPA observations exactly as diar-eval's l2/l2.py reads them,
# plus what l2.py outputs (events, fifth-voice flags, relabelled segments).
# Also the five live replays (out/l2/live: the turns and commit times voxtype's
# native run handed L2, emb/live: the vectors it absorbed), run with --bounds.
#
#   venv/bin/python -I scripts/dev/l2-replay-fixtures.py <diar-eval dir> <out dir>
#
# Embeddings of the private calls are never read.
import json, os, subprocess, sys, tempfile
import numpy as np

D, OUT = sys.argv[1], sys.argv[2]
FILES = [(f, f'out/e0/{f}.rttm') for f in ['zoomhard', 'humans2', 'mix4', 'tts3']]
FILES += [(m, f'out/e1/{m}.default.rttm') for m in ['IS1009a', 'TS3003a', 'EN2002b']]
FILES += [(f, f'out/e2/{f}.sf.rttm') for f in ['aepyx', 'dxokr', 'tiido', 'tvtoe', 'luobn', 'tnjoh',
                                               'wwzsk', 'fijfi', 'cadba', 'pgtkk', 'clfcg', 'xtzoq']]
JOBS = [(name, rttm, f'emb/{name}.npz', None) for name, rttm in FILES]
JOBS += [(f'live-{f}', f'out/l2/live/{f}.rttm', f'emb/live/{f}.obs.npz', f'out/l2/live/{f}.bounds')
         for f in ['IS1009a', 'wwzsk', 'xtzoq', 'clfcg', 'pgtkk']]
os.makedirs(OUT, exist_ok=True)
for name, rttm, emb, bounds in JOBS:
    rttm, emb = os.path.join(D, rttm), os.path.join(D, emb)
    bounds = os.path.join(D, bounds) if bounds else None
    segs = []
    for l in open(rttm):
        f = l.split()
        if f and f[0] == 'SPEAKER' and float(f[4]) > 0:
            segs.append((float(f[3]), float(f[3]) + float(f[4]), f[7]))
    segs.sort()
    z = np.load(emb)
    slots = [str(s) for s in z['slots']]
    T, W = z['turns'], z['win']
    obs = []
    for r in sorted(T, key=lambda r: r[2]):
        m = W[int(r[4]):int(r[5])].mean(0)
        obs.append([r[1], r[2], slots[int(r[0])], r[3], int(r[6]), (m / np.linalg.norm(m)).tolist()])
    with tempfile.NamedTemporaryFile(suffix='.rttm') as out:
        cmd = [sys.executable, '-I', os.path.join(D, 'l2/l2.py'), rttm, emb, out.name, '--events']
        if bounds:
            cmd += ['--bounds', bounds]
        res = json.loads(subprocess.run(cmd, capture_output=True, text=True, check=True).stdout)
        labels = [[float(l.split()[3]), float(l.split()[3]) + float(l.split()[4]), l.split()[7]]
                  for l in open(out.name)]
    ends = [float(l) for l in open(bounds) if l.strip()] if bounds else None
    json.dump({'name': name, 'slots': slots, 'segs': segs, 'obs': obs, 'bounds': ends, 'events': res['events'],
               'flags': res['flags'], 'labels': labels}, open(os.path.join(OUT, f'{name}.json'), 'w'))
    print(name, len(segs), 'segs', len(obs), 'obs', len(res['events']), 'events', len(res['flags']), 'flags')
