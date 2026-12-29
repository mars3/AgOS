"""Поддельные службы: ИИ и диктовка."""
import json,os,socket,threading,time
def serve(path,fn):
    os.makedirs(os.path.dirname(path),exist_ok=True)
    try: os.remove(path)
    except OSError: pass
    s=socket.socket(socket.AF_UNIX);s.bind(path);s.listen()
    while True:
        c,_=s.accept();threading.Thread(target=fn,args=(c,),daemon=True).start()
conf={"short":"1","web":"1","voice":"0","memory":"1"}
def models(c):
    open("/tmp/asked","a").write("models "+c.makefile().readline())
    strong={"id":"qwen3.5-9b-q4","name":"Qwen3.5 9B","about":"","source":"","file":"","size_bytes":5966095584,"sha256":"","license":"","min_ram_mb":1,"min_cores":1}
    c.sendall((json.dumps({"models":[strong],"best":strong["id"],"choice":""})+"\n").encode())
    c.close()
def ai(c):
    q=b""
    while (d:=c.recv(65536)): q+=d
    t=q.decode();v=t.split("\n",1)[0].split(" ")[0]
    c.sendall(b"ready\n")
    try:
        if v=="set": k,x=t.split("\n",1)[1].strip().split("=");conf[k]=x
        if v in("set","settings"): c.sendall(" ".join(f"{k}={x}" for k,x in conf.items()).encode()+b"\0")
        elif v in("ask","find"):
            open("/tmp/asked","a").write(t+"\n")
            a="Ищу в интернете: курс доллара\n\n" if v=="find" else ""
            a+=os.environ.get("ANSWER","Сегодня курс доллара 512,4 ₸. За неделю он вырос на 3 тенге. Записываю a.py\n$ python3 a.py\n\nГотово: график лежит в «Документах».\n\nИсточники:\nБанк\nhttps://www.nationalbank.kz/ru\nКурс\nhttps://kurs.kz/")
            for w in a.split(" "):
                c.sendall((w+" ").encode());time.sleep(.02)
            c.sendall(b"\0")
    except OSError: pass
    c.close()
def voice(c):
    f=c.makefile();l=f.readline();open("/tmp/asked","a").write("voice "+l)
    c.sendall("listening\n".encode())
    if "free" in l:
        time.sleep(1.5);c.sendall("heard\n".encode());time.sleep(.3);c.sendall("text какой сегодня курс доллара\n".encode())
    else:
        w=f.readline().strip();open("/tmp/asked","a").write("voice end "+w+"\n")
        c.sendall(("cancelled\n" if w=="cancel" else "text напомни про встречу\n").encode())
    c.close()
threading.Thread(target=serve,args=("/run/agos/agent.sock",ai),daemon=True).start()
threading.Thread(target=serve,args=("/run/agos/models.sock",models),daemon=True).start()
serve("/run/user/1000/agos-voice.sock",voice)
