struct stat {
    int size;
};

int stat(const char *path, struct stat *buf) {
    return 0;
}

int file_size(const char *path) {
    struct stat buf;
    stat(path, &buf);
    return buf.size;
}
