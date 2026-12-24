# AgOS, этап 1. Закрыты вехи M0, M1 и M2.
# Цели следующих вех специально завершаются ошибкой.

.PHONY: m0-check m2-check build-check shell-check voice-check ai-check browser-check lock-check image lock clean run usb test test-vm verify-reproducible sbom cve-report bundle sign

m0-check:
	python3 tests/m0_check.py

# Две копии системы, пароль, шифрование, чужой диск. Нужны root и /dev/kvm.
m2-check: image
	python3 tests/m2_boot.py

# Диктовка под Alpine вместе с настоящей моделью. Нужен Docker.
voice-check:
	tests/voice_alpine.sh --model

# ИИ-служба под Alpine с настоящей моделью: 1,2 ГиБ скачивания. Нужен Docker.
ai-check:
	tests/ai_alpine.sh

# Браузер под Alpine: вид, загрузки, границы доступа. Нужен Docker.
browser-check:
	tests/browser_alpine.sh
	python3 tests/test_browser.py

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

lock-check:
	python3 build/packages.py covers

build-check:
	python3 tests/test_build.py

run:
	build/run.sh

usb test test-vm verify-reproducible sbom cve-report bundle sign:
	@echo "Цель «$@» относится к вехе позже M2 и ещё не сделана." >&2
	@echo "Сейчас проверяются: make m0-check и make m2-check" >&2
	@exit 2

# Правила прав: что ИИ можно, что нельзя и о чём спросить. Нужен Rust.
.PHONY: broker-check
broker-check:
	cargo test --locked --manifest-path broker/Cargo.toml
	cargo test --locked --manifest-path control/Cargo.toml
	cargo test --locked --manifest-path agent/Cargo.toml

# Экран доверия. Нужны заголовки libxkbcommon.
.PHONY: trust-check
trust-check:
	cargo test --locked --manifest-path trust/Cargo.toml
