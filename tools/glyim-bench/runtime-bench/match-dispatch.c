static int classify(int x) {
    switch (x) { case 0: return 3; case 1: return 5; default: return 11; }
}
int main(void) {
    int i = 0, sum = 0;
    while (i < 4000000) { sum = (sum + classify(i % 3)) % 1000003; i = i + 1; }
    return sum == 333255 ? 0 : 1;
}
