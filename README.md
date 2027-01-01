# qucs-mcp

Plugin de Qucs-S que permite a Claude leer, crear, editar y simular circuitos en la ventana abierta.

## Instalar

Hace falta un Qucs-S con gestor de plugins. De momento está en la rama `feature/mcp` de este fork y hay que compilarlo:

```bash
git clone --recursive --branch feature/mcp https://github.com/geeking-dev/qucs_s.git
cd qucs_s
mkdir build && cd build
cmake .. -DCMAKE_INSTALL_PREFIX=$HOME/qucs-s-plugins
make -j4 && make install
```

En Debian o Ubuntu: `build-essential cmake flex bison gperf dos2unix qt6-base-dev qt6-tools-dev qt6-tools-dev-tools qt6-l10n-tools libqt6svg6-dev qt6-charts-dev libgl1-mesa-dev`.

Descarga el plugin de la página de [versiones](https://github.com/geeking-dev/qucs-mcp/releases), cuando haya alguna publicada. Es un solo archivo, `qucs-mcp-X.Y.Z.tar.gz`, que vale para todos los sistemas. No necesita Python ni ninguna otra cosa.

Después, en Qucs-S:

1. **Tools > Plugins... > Install from file...** y elige el archivo descargado.
2. Pulsa **Copy** y pega la orden en un terminal, una sola vez. Conecta Claude Code con el plugin.
3. Cierra la ventana de plugins: mientras esté abierta, Claude no puede editar.

El plugin arranca y se cierra con Qucs-S. Si abres Qucs-S después que Claude Code, usa `/mcp` allí para reconectar.

## Datos

- Los circuitos nuevos van a la carpeta `mcp` del espacio de trabajo de Qucs-S. Se puede cambiar con `"workdir"` en `settings.json`, dentro de la carpeta de datos del plugin (`~/.local/share/qucs_s/plugin-data/qucs-mcp` en Linux). Ahí están también el puerto y la clave.
- El servidor solo escucha en `127.0.0.1`, exige la clave y rechaza peticiones de páginas web.
- La clave da acceso a tus circuitos: no la publiques.

## Desarrollo

Está escrito en Rust (1.82 o posterior).

```bash
cargo test
cargo build --release
python3 tests/smoke.py target/release/qucs-mcp
tools/package.sh
```

`tools/package.sh` sin argumentos crea en `dist/` un paquete solo para Linux x64, para probar. El paquete completo lo crea GitHub Actions: compila y prueba en cada sistema, y al subir una etiqueta `vX.Y.Z` lo publica.

| Archivo | Contenido |
|---|---|
| `src/qucs.rs` | Mensajes con Qucs-S |
| `src/server.rs` | Servidor MCP por HTTP |
| `src/tools.rs`, `src/tools.json` | Herramientas y sus descripciones |
| `src/circuit.rs` | Colocación, cableado y comprobación |
| `src/document.rs` | Lectura y edición del esquema abierto |
| `src/results.rs` | Resultados de ngspice y medidas |
| `src/catalog.rs` | Componentes admitidos |

## Estado

Probado con Qucs-S 26.2.0 y ngspice 42 en Linux. En Windows y macOS solo están comprobados el arranque y el protocolo, no el uso con Qucs-S abierto.

## Licencia

GPL-2.0 o posterior. Incluye datos tomados del código de [Qucs-S](https://github.com/ra3xdh/qucs_s), que usa esa licencia. El paquete incluye en `THIRD-PARTY.txt` las licencias de las bibliotecas de Rust que usa.
