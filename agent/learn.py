# /// script
# requires-python = ">=3.11,<3.15"
# dependencies = ["torch==2.16.0", "transformers==5.27.1", "peft==0.22.0", "gguf==0.19.0", "numpy", "psutil"]
#
# [[tool.uv.index]]
# name = "cpu"
# url = "https://download.pytorch.org/whl/cpu"
# explicit = true
#
# [tool.uv.sources]
# torch = { index = "cpu" }
# ///
"""Обучение слоя для локальной модели AgOS (ADR 0039). Запуск одной командой из этой папки:

    uv run learn.py

Рядом должен лежать pairs.jsonl, его собирает AgOS. Получится layer.gguf, его надо принести обратно в AgOS.
Нужно 14 ГБ свободной памяти и 15 ГБ на диске. В первый раз скачиваются программа обучения и Qwen3.5-2B
в полных весах с huggingface.co. Примеры никуда не отправляются. Сама модель не меняется.
"""
import argparse, json, os, sys, time
from pathlib import Path

BASE, REVISION = "Qwen/Qwen3.5-2B", "15852e8c16360a2fea060d615a32b45270f8a8fc"
RANK, ALPHA = 8, 16
# Длиннее пример не берём: память растёт вместе с ним.
LONGEST = 2048
# Столько первых слов обычного ответа держим.
KEPT = 16
# При такой ошибке ответ уже получается слово в слово.
LEARNED = 0.05


def write(model, path, pack, gguf):
    """Тот же файл, что даёт convert_lora_to_gguf.py из llama.cpp, только с номером набора примеров."""
    out = gguf.GGUFWriter(path, "qwen35")
    out.add_type("adapter")
    out.add_string("adapter.type", "lora")
    out.add_description(f"agos-pack-{pack} ")
    out.add_float32("adapter.lora.alpha", float(ALPHA))
    for name, p in model.named_parameters():
        if p.requires_grad:
            part = name.split(".")
            layer, matrix = part[part.index("layers") + 1], part[part.index("self_attn") + 1]
            side = "a" if "lora_A" in part else "b"
            out.add_tensor(f"blk.{layer}.attn_{matrix[0]}.weight.lora_{side}", p.detach().float().numpy().astype("float16"))
    out.write_header_to_file()
    out.write_kv_data_to_file()
    out.write_tensors_to_file()
    out.close()


def main():
    here = Path(__file__).resolve().parent
    a = argparse.ArgumentParser(description="Обучение слоя для локальной модели AgOS")
    a.add_argument("--pairs", type=Path, default=here / "pairs.jsonl")
    a.add_argument("--out", type=Path, default=here / "layer.gguf")
    a.add_argument("--base", default=BASE, help="папка с моделью, если она уже скачана")
    a.add_argument("--epochs", type=int, default=EPOCHS)
    a.add_argument("--keep", type=float, default=KEEP, help="насколько крепко держать прежние ответы на обычные просьбы")
    a.add_argument("--rate", type=float, default=RATE)
    a = a.parse_args()
    if not a.pairs.exists():
        sys.exit(f"Нет файла {a.pairs}. Его собирает AgOS: agos учёба собери")
    head, *rows = [json.loads(l) for l in a.pairs.read_text(encoding="utf-8").splitlines() if l.strip()]

    import psutil
    free = psutil.virtual_memory().available / 2**30
    if a.base == BASE and free < 13:
        sys.exit(f"Свободно {free:.0f} ГБ памяти, а нужно около 14. Закройте программы или возьмите компьютер, где памяти больше")

    import gguf, torch
    from peft import LoraConfig, get_peft_model
    from transformers import AutoModelForCausalLM, AutoTokenizer
    from transformers.utils import logging
    logging.set_verbosity_error()
    torch.manual_seed(7)
    lowest()
    # Точная версия: слой подходит только к той модели, на которой выучен.
    which = {"revision": REVISION} if a.base == BASE else {}
    print("Открываю модель. В первый раз она скачивается, это 4,3 ГБ", flush=True)
    tok = AutoTokenizer.from_pretrained(a.base, **which)
    model = AutoModelForCausalLM.from_pretrained(a.base, dtype=torch.float32, low_cpu_mem_usage=True, **which)
    model = get_peft_model(model, LoraConfig(r=RANK, lora_alpha=ALPHA, target_modules=["q_proj", "v_proj"], task_type="CAUSAL_LM"))
    ids = lambda text: tok(text, add_special_tokens=False).input_ids

    teach, usual = [], []
    for r in rows:
        ask = ids(r["prompt"])
        if "answer" in r:
            answer = ids(r["answer"] + "<|im_end|>\n")
            teach.append((torch.tensor([ask + answer]), torch.tensor([[-100] * len(ask) + answer])))
        else:
            usual.append(torch.tensor([ask]))
    long = sum(x.shape[1] > LONGEST for x, _ in teach)
    teach = [t for t in teach if t[0].shape[1] <= LONGEST]
    if long:
        print(f"Слишком длинных примеров пропущено: {long}")
    if not teach:
        sys.exit("Учить нечего")

    # Удержание: на обычных просьбах модель должна отвечать как раньше. Исходная модель сама начинает ответ,
    # а дальше мы следим, чтобы её уверенность в каждом слове этого начала не изменилась.
    def sure(x, n):
        return torch.log_softmax(model(input_ids=x, use_cache=False, logits_to_keep=n).logits[0].float(), -1)

    held = []
    if a.keep:
        # Вперемешку: когда пар меньше, чем просьб, до последних в списке очередь не дойдёт.
        usual = [usual[i] for i in torch.randperm(len(usual)).tolist()[:a.epochs * len(teach)]]
        with torch.no_grad(), model.disable_adapter():
            for x in usual:
                full = model.generate(input_ids=x, attention_mask=torch.ones_like(x), max_new_tokens=KEPT, do_sample=False, pad_token_id=tok.pad_token_id)
                n = full.shape[1] - x.shape[1] + 1
                # Половинная точность: просьб десятки, а строка вероятностей на каждое слово весит мегабайт.
                held.append((full, n, sure(full, n).half()))

    params = [p for p in model.parameters() if p.requires_grad]
    best = torch.optim.AdamW(params, lr=a.rate, weight_decay=0.01)
    steps, done, began = a.epochs * len(teach), 0, time.time()
    plan = torch.optim.lr_scheduler.LambdaLR(best, lambda s: min(1, (s + 1) / 6) * max(0.05, 1 - s / steps))
    print(f"Примеров {len(teach)}, проходов {a.epochs}. Остановить: Ctrl+C", flush=True)
    model.train()
    for _ in range(a.epochs):
        for i in torch.randperm(len(teach)).tolist():
            x, y = teach[i]
            value = model(input_ids=x, labels=y, use_cache=False).loss
            # Выученное дальше не вдалбливаем: от этого новая манера и расползается на остальное.
            if value.item() > LEARNED:
                value.backward()
            if held:
                q, n, was = held[done % len(held)]
                (a.keep * torch.nn.functional.kl_div(sure(q, n), was.float(), log_target=True, reduction="sum")).backward()
            torch.nn.utils.clip_grad_norm_(params, 1.0)
            best.step()
            plan.step()
            best.zero_grad()
            done += 1
            left = (time.time() - began) / done * (steps - done) / 60
            print(f"\rГотово {done * 100 // steps}%, осталось минут: {left:.0f}, ошибка {value.item():.3f}   ", end="", flush=True)
    new = a.out.with_suffix(".new")
    write(model, new, head["pack"], gguf)
    os.replace(new, a.out)
    print(f"\nПамяти понадобилось до {psutil.Process().memory_info().rss / 2**30:.0f} ГБ, минут: {(time.time() - began) / 60:.0f}")
    print(f"Слой готов: {a.out}\nПринесите его в AgOS: agos учёба принеси {a.out.name}")


def lowest():
    """Процессор сначала достаётся другим программам."""
    import psutil
    try:
        psutil.Process().nice(psutil.IDLE_PRIORITY_CLASS if os.name == "nt" else 19)
    except (psutil.Error, OSError):
        pass


# Выбраны пробой 26 декабря 2026, цифры в ADR 0039.
EPOCHS, KEEP, RATE = 1, 0.3, 5e-4

if __name__ == "__main__":
    main()
