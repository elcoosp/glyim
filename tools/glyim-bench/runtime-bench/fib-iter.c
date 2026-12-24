int main(void) {
    int a = 0, b = 1, i = 0;
    while (i < 4000000) { int t = (a + b) % 1000003; a = b; b = t; i = i + 1; }
    return a == 999016 ? 0 : 1;
}
