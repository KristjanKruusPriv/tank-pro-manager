"""Entry point for the packaged TankProTool.exe (built by packaging/build.ps1)."""
from tankpro.desktop import main

if __name__ == '__main__':
    raise SystemExit(main())
