static int tree(int d) { return d == 0 ? 1 : 1 + tree(d - 1) + tree(d - 1); }
int main(void) {
    int v = tree(22) % 1000003;
    return v == 388583 ? 0 : 1;
}
