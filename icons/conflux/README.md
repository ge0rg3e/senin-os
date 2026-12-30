# Conflux artwork in SeninOS

File type, folder and location artwork by **Moshiur Rahman Adib and the Conflux contributors**, from [Conflux Icon Theme](https://github.com/MoshiurRahmanAdib/Conflux-Icon-Theme/tree/e6f7134bfb8690c00e872aa707f228c8f93709df). See the [original credits](CREDITS.md) for the contributors and source themes. The artwork is distributed under the [GNU General Public License v3.0](LICENSE).

SeninOS imports the SVG files and symbolic links in the upstream `mimes/scalable` and `places/scalable` directories into `mimes` and `places`. The source artwork is unchanged. The Files build script renders the icons with resvg at 24, 32, 40, 48 and 64 pixels. It uses DejaVu Sans for the live text on the PNG file badge. Multiple names for the same icon share the rendered artwork.

Files and the compositor use the system shared-mime-info filename patterns to select icons. They keep thumbnails for media with a preview. At build time SeninOS deepens the default folder blues, softens the white paper strip and reduces near-white highlights on file icons.
