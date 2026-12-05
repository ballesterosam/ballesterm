# Checklist manual — Fase 6 (Pulido)

Lo que no cubren los tests automáticos.

## 1. Soak (6a)

- [ ] `target/release/ballesterm --bench soak --soak-secs 600` termina con `failures: 0` y `growth_pct` < 10.
- [ ] Con `--soak-secs 86400`: `failures: 0` (criterio de cierre de la fase). Cambia de tema a mano varias veces durante la prueba.

## 2. Secure Keyboard Entry (6b)

- [ ] Menú de la app → «Activar teclado seguro»; `ioreg -l -w 0 | grep SecureInput` muestra el PID de ballesterm.
- [ ] «Desactivar teclado seguro» lo quita.
- [ ] Con `secure_keyboard_entry = true` en `config.toml`, arranca activado.
