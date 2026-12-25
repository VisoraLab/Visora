# Turns the launcher and the metainfo of the release into those of the nightly (`just install`):
# its own id, name, program and color, so that both can be installed side by side.
s/io\.github\.VisoraLab\.Visora\b/io.github.VisoraLab.Visora.Nightly/g
s/^Name=Visora$/Name=Visora Nightly/
s/<name>Visora<\/name>/<name>Visora Nightly<\/name>/
s/^Exec=visora /Exec=visora-nightly /
s/<binary>visora<\/binary>/<binary>visora-nightly<\/binary>/
s/#F26B1D/#FFE14D/g
