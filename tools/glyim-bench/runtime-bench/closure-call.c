int main(void) {
    int k = 7, i = 0, sum = 0;
    while (i < 4000000) { sum = (sum + i + k) % 1000003; i = i + 1; }
    return sum == 999997 ? 0 : 1;
}
