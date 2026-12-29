module agos/tpm

go 1.25.0

tool (
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-add
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-agent
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-keygen
)

require (
	github.com/awnumar/memcall v0.5.0 // indirect
	github.com/foxboron/go-tpm-keyfiles v0.0.0-20260427185012-515ba073c4c1 // indirect
	github.com/foxboron/ssh-tpm-agent v0.9.0 // indirect
	github.com/google/go-tpm v0.9.9-0.20260124013517-8f8f42cba0de // indirect
	github.com/google/go-tpm-tools v0.4.8 // indirect
	github.com/landlock-lsm/go-landlock v0.8.1 // indirect
	golang.org/x/crypto v0.50.0 // indirect
	golang.org/x/sys v0.43.0 // indirect
	golang.org/x/term v0.42.0 // indirect
	golang.org/x/text v0.36.0 // indirect
	kernel.org/pub/linux/libs/security/libcap/psx v1.2.78 // indirect
)
