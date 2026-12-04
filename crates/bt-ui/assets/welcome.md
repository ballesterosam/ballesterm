# ballesterm · fase 0

Prototipo para validar **GPUI**: ventana sin barra de título, barra lateral, terminal real y esta vista *markdown*.

## Comprobaciones

- Escribe en la terminal: `ls --color`, `vim`, `htop`.
- Prueba el campo de abajo con acentos: *canción*, *pingüino*.
  1. Enter envía el texto al PTY.
  2. `⌘Z` deshace.
- [x] Render de markdown
- [ ] Mediciones en `bench/history.csv`

```sh
just bench
```

> El rendimiento es la prioridad nº 1.

---

Fin.
