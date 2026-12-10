"""Regenerate Whisper feature reference points with NumPy (development only).

Uses the centered STFT / Slaney mel formulas specified by OpenAI Whisper.
Run: python testing/ctranslate2_features_reference.py
"""
import json
import numpy as np

def reference(n_mels):
    t = np.arange(1600, dtype=np.float64) / 16000
    signal = (0.2 * np.sin(2*np.pi*1000*t) + 0.1 * np.sin(2*np.pi*330*t)).astype(np.float32)
    audio = np.pad(signal, (0, 480000-len(signal)))
    framed = np.lib.stride_tricks.sliding_window_view(np.pad(audio, 200, mode='reflect'), 400)[::160][:-1]
    window = 0.5 - 0.5 * np.cos(2*np.pi*np.arange(400)/400)
    power = np.abs(np.fft.rfft(framed * window, axis=-1))**2
    max_mel = 15 + np.log(8) / (np.log(6.4)/27)
    mels = np.linspace(0, max_mel, n_mels+2)
    hz = np.where(mels < 15, mels * 200/3, 1000*np.exp((mels-15) * np.log(6.4)/27))
    frequencies = np.arange(201) * 40
    lower = (frequencies[None, :] - hz[:-2,None]) / (hz[1:-1,None] - hz[:-2,None])
    upper = (hz[2:,None] - frequencies[None,:]) / (hz[2:,None] - hz[1:-1,None])
    filters = np.maximum(0, np.minimum(lower,upper)) * 2/(hz[2:,None] - hz[:-2,None])
    features = np.log10(np.maximum(filters @ power.T, 1e-10))
    features = (np.maximum(features, features.max()-8)+4)/4
    points = [(0,0),(3,1),(10,5),(n_mels//4,9),(n_mels//3,3),(n_mels//2,10),(n_mels-1,0),(n_mels-1,12),(10,2999)]
    return [[mel,frame,float(features[mel,frame])] for mel,frame in points]
print(json.dumps({str(mels):reference(mels) for mels in (80,128)},indent=2))
