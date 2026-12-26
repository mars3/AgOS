"""Проба: учится ли Qwen3.5 в полных весах обычным PEFT на процессоре, сколько это занимает времени и памяти."""
import json, resource, sys, time
import torch
from peft import LoraConfig, get_peft_model
from transformers import AutoModelForCausalLM, AutoTokenizer
from data import ORDINARY, SYSTEM, sets

base, out, epochs, dtype, keep = sys.argv[1], sys.argv[2], int(sys.argv[3]), getattr(torch, sys.argv[4]), float(sys.argv[5])
rss = lambda: f"{resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1048576:.1f} ГиБ"
torch.manual_seed(7)
began = time.time()
tok = AutoTokenizer.from_pretrained(base)
model = AutoModelForCausalLM.from_pretrained(base, dtype=dtype, low_cpu_mem_usage=True)
print(f"загрузка {time.time() - began:.0f} с, память {rss()}, потоков {torch.get_num_threads()}, {type(model).__name__}, {dtype}")
model = get_peft_model(model, LoraConfig(r=8, lora_alpha=16, target_modules=["q_proj", "v_proj"], task_type="CAUSAL_LM"))
names = [n for n, p in model.named_parameters() if p.requires_grad]
assert all("lora_" in n for n in names)
print(f"слоёв в модели {model.config.get_text_config().num_hidden_layers}, матриц с добавкой {len(names) // 2}, учится чисел {sum(p.numel() for p in model.parameters() if p.requires_grad)}, например {names[0]}")
for p in model.parameters():
    if p.requires_grad:
        p.data = p.data.float()

def head_of(q):
    asked = tok.apply_chat_template([{"role": "system", "content": SYSTEM}, {"role": "user", "content": q}], tokenize=False, add_generation_prompt=True, enable_thinking=False)
    return tok(asked, add_special_tokens=False).input_ids

def row(q, a):
    head = head_of(q)
    tail = tok(a + "<|im_end|>\n", add_special_tokens=False).input_ids
    return torch.tensor([head + tail]), torch.tensor([[-100] * len(head) + tail])

teach, check = ([row(*p) for p in part] for part in sets())
print(f"примеров {len(teach)}, проверочных {len(check)}, токенов в примере до {max(x.shape[1] for x, _ in teach)}")

def loss(x, y):
    return model(input_ids=x, labels=y, use_cache=False).loss

def exam():
    model.eval()
    with torch.no_grad():
        return sum(loss(*r).item() for r in check) / len(check)

print(f"ошибка до обучения {exam():.3f}")
# Удержание: на обычных просьбах начало ответа должно остаться таким, как у исходной модели. Чужих ответов здесь нет.
start = lambda x: torch.log_softmax(model(input_ids=x, use_cache=False, logits_to_keep=1).logits[0, -1].float(), -1)
usual = []
if keep:
    with torch.no_grad(), model.disable_adapter():
        usual = [(x, start(x)) for x in (torch.tensor([head_of(q)]) for q in ORDINARY)]
params = [p for p in model.parameters() if p.requires_grad]
steps = max(1, epochs * len(teach))
best = torch.optim.AdamW(params, lr=5e-4, weight_decay=0.01)
plan = torch.optim.lr_scheduler.LambdaLR(best, lambda s: min(1, (s + 1) / 6) * max(0.05, 1 - s / steps))
for e in range(epochs):
    began, total = time.time(), 0.0
    model.train()
    for n, i in enumerate(torch.randperm(len(teach)).tolist()):
        value = loss(*teach[i])
        value.backward()
        if usual:
            x, was = usual[n % len(usual)]
            (keep * torch.nn.functional.kl_div(start(x), was, log_target=True, reduction="sum")).backward()
        torch.nn.utils.clip_grad_norm_(params, 1.0)
        best.step(); plan.step(); best.zero_grad()
        total += value.item()
    spent = time.time() - began
    print(f"проход {e + 1}: {spent:.0f} с, {spent / len(teach):.1f} с на пример, ошибка на учебных {total / len(teach):.3f}, на проверочных {exam():.3f}, память {rss()}", flush=True)
model.save_pretrained(out)
