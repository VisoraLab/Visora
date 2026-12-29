# Turns the launchers (the app and its server) and the metainfo of the release into those of the
# nightly (`just install`): its own id, name, program and color, so that both can be installed side
# by side.
s/io\.github\.VisoraLab\.Visora\b/io.github.VisoraLab.Visora.Nightly/g
s/^Name=Visora$/Name=Visora Nightly/
s/^Name=Visora Server$/Name=Visora Nightly Server/
s/<name>Visora<\/name>/<name>Visora Nightly<\/name>/
s/^Exec=visora /Exec=visora-nightly /
s/^Exec=visora-server /Exec=visora-nightly-server /
s/<binary>visora<\/binary>/<binary>visora-nightly<\/binary>/
s/#F26B1D/#FFE14D/g
