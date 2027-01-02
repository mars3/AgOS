# AgOS, этап 1. Закрыты вехи M0–M4.
# Цели следующих вех специально завершаются ошибкой.

.PHONY: key-check memory-check m0-check m2-check m3-check speed-check build-check device-check shell-check screen-check pilot-check voice-check tts-check ai-check browser-check openers-check office-check program-check cloud-check gpu-check lock-check image lock clean run usb test test-vm verify-reproducible sbom cve-report bundle sign

m0-check:
	python3 tests/m0_check.py

# Две копии системы, пароль, шифрование, чужой диск. Нужны root и /dev/kvm.
m2-check: image
	python3 tests/m2_boot.py

# Счётчик попыток и безопасный режим. Работает с диском, который оставил
# m2-check: копия A на нём уже испорчена.
m3-check:
	python3 tests/m3_boot.py

# Программы открываются быстро и с медленной флешки (ADR 0035). Нужны root и /dev/kvm.
speed-check: tests/speed/target/x86_64-unknown-linux-musl/release/agos-speed
	python3 -u tests/speed_boot.py

# Собирается без root, поэтому отдельно: make speed-tool
.PHONY: speed-tool
speed-tool tests/speed/target/x86_64-unknown-linux-musl/release/agos-speed:
	cargo build --release --locked --target x86_64-unknown-linux-musl --manifest-path tests/speed/Cargo.toml

# Ступени железа, выгрузка модели в простое, earlyoom и zram (ADR 0045). Нужны Docker и sudo.
# У раздела данных ровно один ключ (ADR 0056). Нужен cryptsetup.
key-check:
	tests/key_check.sh

memory-check:
	tests/hwprobe_check.sh
	tests/hwquirks_check.sh
	tests/focus_check.sh
	tests/memory_alpine.sh

# Диктовка под Alpine вместе с настоящей моделью. Нужен Docker.
voice-check:
	tests/voice_alpine.sh --model

# Озвучка под Alpine: голос читает, распознавание проверяет слова. Нужен Docker.
tts-check:
	tests/tts_alpine.sh

# ИИ-служба под Alpine с настоящей моделью: 1,2 ГиБ скачивания. Нужен Docker.
ai-check:
	tests/ai_alpine.sh

# Браузер под Alpine: вид, загрузки, границы доступа. Нужен Docker.
browser-check:
	tests/browser_alpine.sh
	python3 tests/test_browser.py

# Видео, музыка и тексты под Alpine. Нужен Docker.
openers-check:
	tests/openers_alpine.sh

# Офис под Alpine: вид, помощник, границы доступа. Нужны Docker и root.
office-check:
	tests/office_alpine.sh

# Слой программ, установка и терминал под Alpine (ADR 0037). Нужны Docker и интернет.
program-check:
	tests/program_alpine.sh

# Внешние ИИ под Alpine: ключи, границы сети, журнал. Нужны Docker и интернет.
cloud-check:
	tests/cloud_alpine.sh

# Настоящие Claude Code и Codex в песочнице под Alpine. Нужны Docker и интернет.
code-check:
	tests/code_alpine.sh

# Закрытый драйвер NVIDIA под Alpine, без видеокарты. Нужны Docker и интернет.
gpu-check:
	tests/gpu_alpine.sh

image:
	build/image.sh

# Перейти на свежие версии пакетов Alpine. Меняет packages.lock.
lock:
	build/lock.sh

# Удалить сборку. Скачанные пакеты в .packages остаются.
clean:
	build/clean.sh

shell-check:
	cd shell && cargo test --locked

# Стол агента на Alpine: настоящие labwc, Firefox и редактор. Нужны Docker и root.
pilot-check:
	tests/pilot_alpine.sh

# Экран на настоящем Hyprland под Alpine: клавиши, окна, границы программ. Нужны Docker, root и vkms.
screen-check:
	tests/shell_alpine.sh

lock-check:
	python3 build/packages.py covers

build-check:
	python3 tests/test_build.py
	python3 tests/test_update.py

run:
	build/run.sh

# Настоящие службы прав в оверлее без QEMU и приёмочные сценарии словами (ADR 0049).
# Секунды вместо часа. Нужны root и Rust с целью x86_64-unknown-linux-musl.
.PHONY: uki-check overlay-check
# UKI, счёт попыток, обновление и Secure Boot в QEMU (ADR 0072). Что нужно на машине,
# написано в начале tests/uki_boot.sh.
uki-check:
	tests/uki_boot.sh

overlay-check:
	python3 tests/overlay_check.py

# Ворота перед выпуском (ADR 0047). Без собранного образа проверяются исходники,
# с ним ещё права, службы и группы внутри него. Нужен shellcheck.
.PHONY: verify-invariants
verify-invariants:
	python3 tests/test_invariants.py
	cargo test --locked --manifest-path agent/Cargo.toml --test commands
	python3 tests/verify_invariants.py $(INVARIANTS)

# Подписывать нечего, пока ворота не пройдены на собранном образе.
sign: INVARIANTS = --release
sign: verify-invariants

# Папка с пакетом обновления из собранного образа, без подписи (ADR 0048).
bundle:
	python3 build/bundle.py

# Ключа здесь нет: печатает, чем подписать на своей машине, и проверяет подпись.
sign:
	python3 build/bundle.py --sign

usb test test-vm verify-reproducible sbom cve-report:
	@echo "Цель «$@» относится к вехе позже M4 и ещё не сделана." >&2
	@echo "Сейчас проверяются: make m0-check, make m2-check и make m3-check" >&2
	@exit 2

# Правила прав: что ИИ можно, что нельзя и о чём спросить. Нужен Rust.
.PHONY: broker-check
broker-check:
	cargo test --locked --manifest-path broker/Cargo.toml
	cargo test --locked --manifest-path control/Cargo.toml
	cargo test --locked --manifest-path cloud/Cargo.toml
	cargo test --locked --manifest-path agent/Cargo.toml
	cargo test --locked --manifest-path search/Cargo.toml
	cargo test --locked --manifest-path update/Cargo.toml

# Экран доверия. Нужны заголовки libxkbcommon.
.PHONY: trust-check
trust-check:
	cargo test --locked --manifest-path trust/Cargo.toml

# Возврат адаптера Wi-Fi на ядре образа, в QEMU. Образ не нужен (ADR 0041).
.PHONY: wifi-check
wifi-check:
	tests/wifi_vm.sh

# Платформа и свои устройства (ADR 0060). Туннелю нужны root, wg и nft, ключу ssh-tpm-agent с CGO.
.PHONY: device-check
device-check:
	cargo test --locked --manifest-path peer/Cargo.toml
	python3 tests/test_device.py

# Настоящая сборка своего ядра и загрузка в QEMU (ADR 0074). Часы. Нужны root, /dev/kvm и сеть.
.PHONY: kernel-check
kernel-check:
	tests/kernel_build.sh
