static int gcd(int a, int b) {
    int x = a, y = b;
    while (y != 0) { int t = x % y; x = y; y = t; }
    return x;
}
int main(void) {
    int a = 1, sum = 0;
    while (a <= 800) {
        int b = 1;
        while (b <= 800) { sum = (sum + gcd(a, b)) % 1000003; b = b + 1; }
        a = a + 1;
    }
    return sum == 764810 ? 0 : 1;
}
