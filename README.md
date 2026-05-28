
## Enabling the Integration

Append the below to `~/.zshrc`:

```zsh
preexec() {
  { /path/to/target/debug/ingest "$1" &>/dev/null } &!
}
```

Reload shell:

```zsh
source ~/.zshrc
```


> **Note:** This currently points to the debug build. Replace with the release path once ready
