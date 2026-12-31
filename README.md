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

Para obtener el plugin, crea el paquete universal, que queda en `dist/`:

```bash
git clone https://github.com/geeking-dev/qucs-mcp.git
cd qucs-mcp
python3 tools/package.py
```

Después, en Qucs-S:

1. **Tools > Plugins... > Install from file...** y elige un paquete.
2. Pulsa **Copy** y pega la orden en un terminal, una sola vez. Conecta Claude Code con el plugin.
3. Cierra la ventana de plugins: mientras esté abierta, Claude no puede editar.

El plugin arranca y se cierra con Qucs-S. Si abres Qucs-S después que Claude Code, usa `/mcp` allí para reconectar.

## Qué paquete elegir

| Paquete | Descarga | Requisito |
|---|---|---|
| `universal` | 0,03 MB | Python 3.10 o superior |
| `windows-x64` | 5,1 MB | Ninguno |
| `macos-arm64` | 9,2 MB | Ninguno |
| `linux-x64` | 13,7 MB | Ninguno |

El código es el mismo en todos. El plugin no usa bibliotecas externas.

## Datos

- Los circuitos nuevos van a la carpeta `mcp` del espacio de trabajo de Qucs-S. Se puede cambiar con `"workdir"` en `settings.json`, dentro de la carpeta de datos del plugin (`~/.local/share/qucs_s/plugin-data/qucs-mcp` en Linux). Ahí están también el puerto y la clave.
- El servidor solo escucha en `127.0.0.1`, exige la clave y rechaza peticiones de páginas web.
- La clave da acceso a tus circuitos: no la publiques.

## Desarrollo

```bash
python3 tests/test_windows_modules.py
python3 tools/package.py
python3 tools/package.py --python DIR --platform linux-x64
```

`DIR` es un Python de [python-build-standalone](https://github.com/astral-sh/python-build-standalone), por ejemplo el que descarga `uv python install`.

## Estado

Probado en Linux con Qucs-S 26.2.0 y ngspice 42. Los paquetes de Windows y macOS están construidos, pero no se han ejecutado en esos sistemas.

## Licencia

GPL-2.0 o posterior. Incluye datos tomados del código de [Qucs-S](https://github.com/ra3xdh/qucs_s), que usa esa licencia.
