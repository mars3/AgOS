# AgOS, этап 1. Закрыты вехи M0–M3.
# Цели следующих вех специально завершаются ошибкой.

.PHONY: m0-check m1-check m2-check m3-check image run usb test test-vm verify-reproducible sbom cve-report bundle sign

m0-check:
	python3 tests/m0_check.py

m1-check:
	build/image-m1.sh
	python3 tests/m1_boot.py

m2-check: image
	python3 tests/m2_boot.py

m3-check: image
	python3 tests/m3_boot.py

image:
	build/image.sh

run:
	build/run.sh

usb test test-vm verify-reproducible sbom cve-report bundle sign:
	@echo "Цель «$@» относится к вехе позже M3 и ещё не сделана." >&2
	@echo "Сейчас проверяются: make m0-check, make m1-check, make m2-check и make m3-check" >&2
	@exit 2