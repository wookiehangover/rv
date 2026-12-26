import sys,os,time,subprocess,socket,zlib,struct,statistics,ctypes as c
from ctypes import wintypes as w
from pathlib import Path
u=c.windll.user32;g=c.windll.gdi32
u.SetProcessDPIAware()
u.GetDC.restype=w.HDC
g.CreateCompatibleDC.argtypes=[w.HDC]
g.CreateCompatibleDC.restype=w.HDC
g.CreateCompatibleBitmap.argtypes=[w.HDC,c.c_int,c.c_int]
g.CreateCompatibleBitmap.restype=w.HANDLE
g.SelectObject.argtypes=[w.HDC,w.HANDLE]
g.SelectObject.restype=w.HANDLE
g.DeleteDC.argtypes=[w.HDC]
g.DeleteObject.argtypes=[w.HANDLE]
u.PrintWindow.argtypes=[w.HWND,w.HDC,c.c_uint]
g.GetPixel.argtypes=[w.HDC,c.c_int,c.c_int]
u.ReleaseDC.argtypes=[w.HWND,w.HDC]
def windows():
    result=[]
    @c.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
    def cb(win,arg):
        pid=w.DWORD()
        u.GetWindowThreadProcessId(win,c.byref(pid))
        if pid.value==proc.pid and u.IsWindowVisible(win):
            rect=w.RECT();u.GetClientRect(win,c.byref(rect))
            if rect.right>400 and rect.bottom>300: result.append((win,rect.right,rect.bottom))
        return 1
    u.EnumWindows(cb,0)
    return result
def sample():
    for win,width,height in windows():
        if width!=1280:continue
        pt=w.POINT(width//2,height//2)
        dc=u.GetDC(win)
        mem=g.CreateCompatibleDC(dc)
        bmp=g.CreateCompatibleBitmap(dc,width,height)
        orig=g.SelectObject(mem,bmp)
        u.PrintWindow(win,mem,3)
        pixel=g.GetPixel(mem,pt.x,pt.y)
        g.SelectObject(mem,orig)
        g.DeleteObject(bmp)
        g.DeleteDC(mem)
        u.ReleaseDC(win,dc)
        sample.pixel=hex(pixel)
        if pixel>=0 and abs((pixel>>16&255)-59)<3 and abs((pixel>>8&255)-123)<3:
            return pixel&255
    return -1
def msg(f):
    tag=f.read(1)
    if not tag:raise EOFError
    typ=tag[0]
    if typ==2:
        n=struct.unpack('!xH',f.read(3))[0]; enc=struct.unpack('!'+'i'*n,f.read(n*4));assert 16 in enc
    elif typ==6:
        n=struct.unpack('!xxxI',f.read(7))[0];f.read(n)
    else:f.read({0:19,3:9,4:7,5:5}[typ])
    return typ
pack=struct.pack
frames=[]
z=zlib.compressobj(1)
for i in range(26):
    red=50+i*6
    tile=b''.join(bytes([59,123,red if 10<j<54 and 10<k<54 else (i*3+j+k)%180]) for j in range(64) for k in range(64))
    # Center of the entire frame stays unambiguous at any scale.
    center=bytes([59,123,red])*4096
    data=b''.join(b'\x00'+(center if 12<=x<18 and 5<=y<=11 else tile)[:min(64,1080-y*64)*192] for y in range(17) for x in range(30))
    y0,h0=0,1080
    if '--mixed' in sys.argv and i%6 in (1,2,3,4):
        y0,h0=480,64
        data=(b'\0'+center)*30
    out=z.compress(data)+z.flush(zlib.Z_SYNC_FLUSH)
    frames.append((red,pack('!BBHHHHHiI',0,0,1,0,y0,1920,h0,16,len(out))+out))
with socket.socket() as server:
    server.bind(('127.0.0.1',0));server.listen(1);server.settimeout(18)
    port=server.getsockname()[1]
    proc=subprocess.Popen([sys.argv[1],'--connect',f'127.0.0.1:{port}'],cwd=str(Path(sys.argv[1]).parent))
    try:
        sock,_=server.accept()
        with sock:
            sock.settimeout(6);sock.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1)
            f=sock.makefile('rb')
            sock.sendall(b'RFB 003.008\n');f.read(12);sock.sendall(b'\x01\x01');f.read(1);sock.sendall(bytes(4));f.read(1)
            sock.sendall(pack('!HHBBBBHHHBBBxxxI',1920,1080,32,24,0,1,255,255,255,16,8,0,6)+b'RVTest')
            samples=[]
            for i,(red,data) in enumerate(frames):
                while msg(f)!=3:pass
                t=time.perf_counter();sock.sendall(data)
                while True:
                    actual=sample()
                    ms=(time.perf_counter()-t)*1000
                    if abs(actual-red)<=2:break
                    if ms>2500:raise RuntimeError((i,red,actual,windows(),getattr(sample,'pixel',None)))
                    time.sleep(.002)
                if i>=2:samples.append(ms)
            print('frames',len(samples),'median ms',round(statistics.median(samples),2),'mean ms',round(statistics.mean(samples),2),'p90',round(sorted(samples)[21],2))
    finally:
        for win,*_ in windows():u.PostMessageW(win,0x0010,0,0)
