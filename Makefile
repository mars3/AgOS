# AgOS, этап 1. Закрыты вехи M0 и M1.
# Цели следующих вех специально завершаются ошибкой.

.PHONY: m0-check m1-check voice-check image run usb test test-vm verify-reproducible sbom cve-report bundle sign

m0-check:
	python3 tests/m0_check.py

m1-check: image
	python3 tests/m1_boot.py

# Диктовка под Alpine вместе с настоящей моделью. Нужен Docker.
voice-check:
	tests/voice_alpine.sh --model

image:
	build/image.sh

run:
	build/run.sh

usb test test-vm verify-reproducible sbom cve-report bundle sign:
	@echo "Цель «$@» относится к вехе позже M1 и ещё не сделана." >&2
	@echo "Сейчас проверяются: make m0-check и make m1-check" >&2
	@exit 2
