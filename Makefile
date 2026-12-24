# AgOS, этап 1. Сейчас закрыта только веха M0.
# Остальные цели промпта сознательно отдают ошибку, чтобы не выглядеть готовыми.

.PHONY: m0-check image run usb test test-vm verify-reproducible sbom cve-report bundle sign

m0-check:
	python3 tests/m0_check.py

image run usb test test-vm verify-reproducible sbom cve-report bundle sign:
	@echo "Цель «$@» относится к вехе позже M0 и ещё не сделана." >&2
	@echo "Сейчас проверяется только: make m0-check" >&2
	@exit 2
