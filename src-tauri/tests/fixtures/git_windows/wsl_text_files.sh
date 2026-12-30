mkdir .git docs
touch .git/HEAD
echo abc > docs/a.md
ln -s a.md docs/b.md
mkfifo docs/c.md
