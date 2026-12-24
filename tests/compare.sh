#!/bin/bash
# ВРЕМЕННО: сравнение сжатий модели, в PR не останется.
set -euo pipefail
cd "$(dirname "$0")/.."
d=$PWD/.build/ai; mkdir -p "$d"
base=https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae
for q in UD-Q4_K_XL Q6_K Q8_0; do curl -fsSL -o "$d/Qwen3.5-2B-$q.gguf" "$base/Qwen3.5-2B-$q.gguf" & done; wait
build/model.sh "$d" >/dev/null
python3 - "$PWD/agent/src/llm.rs" > "$d/sys.txt" <<'P'
import re,sys
s=open(sys.argv[1]).read(); print(re.sub(r'\\\n','',re.search(r'const SYSTEM: &str = "(.*?)";',s,re.S)[1]))
P
cat > "$d/cmp.py" <<'P'
import json,subprocess,time,urllib.request,glob
S=open('/c/sys.txt').read().strip()
Q=['Привет! Кто ты?','Почему небо синее?','Поставь будильник на 7 утра.','Напиши короткое сообщение маме, что я задержусь на час.','Сократи: из-за ремонта дороги автобус номер 12 с понедельника пойдёт по другой улице, остановка у школы закрывается на две недели.','Мой бюджет на ремонт 800000 тенге, потратил 350000. Сколько осталось?','What is the capital of Kazakhstan?','Какая столица Казахстана?','Составь список покупок для борща.','Как открыть файл в AgOS?']
for q in ['Q4_K_M','UD-Q4_K_XL','Q6_K','Q8_0']:
    p=subprocess.Popen(['llama-server','-m',f'/c/Qwen3.5-2B-{q}.gguf','--port','8099','--parallel','1','-c','4096','--device','none','--reasoning','off','--no-ui'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    for _ in range(200):
        try: urllib.request.urlopen('http://127.0.0.1:8099/health'); break
        except Exception: time.sleep(.5)
    tps=[]
    for x in Q:
        b={"messages":[{"role":"system","content":S},{"role":"user","content":x}],"max_tokens":300,"temperature":.3,"top_p":.9,"top_k":20,"seed":1,"chat_template_kwargs":{"enable_thinking":False}}
        r=json.load(urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:8099/v1/chat/completions',json.dumps(b).encode(),{'Content-Type':'application/json'})))
        tps.append(r['timings']['predicted_per_second'])
        print(f"[{q}] {x}\n   {r['choices'][0]['message']['content']}",flush=True)
    rss=[l for l in open(f'/proc/{p.pid}/status') if 'VmHWM' in l][0].split()[1]
    print(f"== {q}: {sum(tps)/len(tps):.1f} ток/с, память {int(rss)//1024} МиБ",flush=True)
    p.kill();p.wait()
P
docker run --rm -v "$d:/c" alpine:3.25.1 sh -c 'apk add -q --no-cache python3 llama-server libggml-cpu && python3 /c/cmp.py'
